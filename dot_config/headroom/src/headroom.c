// headroom: keep room on the performance cores for the things Mack is using.
//
// macOS has no CPU reservation, and `nice` does not move a process's scheduler
// priority here (measured 2026-12-23: 28 spinners at nice 20 starved the phone
// gateway exactly like 28 at nice 0). What does work is Darwin background state
// (`taskpolicy -b`): priority 4, efficiency cores only. So:
//
//   - When fewer than ~2 performance cores are free, the biggest jobs that are
//     NOT essential are put in background state, biggest first, until there is
//     room again. Their children inherit it.
//   - When there is plenty of room again they are let back, one at a time.
//
// It never touches: anything matching essentials.conf, apps in /Applications
// and ~/Applications, system processes, other users' processes, pane shells, or
// a job younger than 3 s (so a hook or a prompt command is never slowed).
//
//   headroom run        the service (LaunchAgent com.mackhaymond.headroom)
//   headroom status     what is held back now, and the last log lines
//   headroom explain    how every busy process is classified; changes nothing
//
// It does not manage memory. Stopping it (SIGTERM) lets everything back.

#include <errno.h>
#include <libproc.h>
#include <mach/mach.h>
#include <mach/mach_time.h>
#include <mach/processor_info.h>
#include <pwd.h>
#include <signal.h>
#include <stdarg.h>
#include <stdbool.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/resource.h>
#include <sys/stat.h>
#include <sys/sysctl.h>
#include <time.h>
#include <unistd.h>

enum {
    MAXP = 12000,       // kern.maxproc on this Mac
    MAXCPU = 64,
    MAXPAT = 200,
    MIN_AGE = 3,        // seconds a job must have lived before it can be held
    SAT_TICKS = 2,      // busy seconds in a row before acting
    CALM_TICKS = 10,    // roomy seconds in a row before letting a job back
    HOLD_MIN = 20,      // seconds a job is held at least; doubles on each repeat
    HOLD_MAX = 300,
    LINGER = 5,         // seconds to keep looking for stragglers afterwards
};
static const double WANT_FREE = 0.20;  // act below this share of P-core idle
static const double AIM_FREE = 0.30;   // hold back enough to reach this
static const double ROOMY = 0.50;      // let jobs back above this
static const double BIG = 0.30;        // cores a job must use to be worth holding
static const double MOST_ASKED = 5.0;  // a job wanting more is let back at this much room

typedef struct {
    pid_t pid, ppid, pgid;
    uint64_t start;     // microseconds; with pid, identifies a process
    uint64_t cpu;       // nanoseconds used so far
    int pri;
    bool essential, sim, simroot;
    double rate;        // cores, over the last tick
    int root;           // index of the job's root process, -1 for essentials
    bool held;          // in background state because of us
    bool settled;       // looked at: its low priority, if any, is its own
} Proc;

typedef struct {
    pid_t pid;
    uint64_t start;
    double demand;      // cores it wanted when it was held
    time_t since, ended;
    int hold;
    bool active;
    char name[96];
} Job;

static Proc A[MAXP], B[MAXP];
static Proc *cur = A, *old = B;
static int ncur, nold;
static Job jobs[256];
static int njobs;
static char *pats[MAXPAT];
static int npats;
static char home[512], statedir[600];
static int ncpu, nperf;
static mach_timebase_info_data_t tb;
static volatile sig_atomic_t stop;

static void say(const char *fmt, ...) {
    char t[32];
    time_t now = time(NULL);
    strftime(t, sizeof t, "%Y-%m-%d %H:%M:%S", localtime(&now));
    printf("%s ", t);
    va_list ap;
    va_start(ap, fmt);
    vprintf(fmt, ap);
    va_end(ap);
    printf("\n");
    fflush(stdout);
}

// ─── configuration ──────────────────────────────────────────────────────────

static void load_conf(void) {
    char p[700], line[512];
    snprintf(p, sizeof p, "%s/.config/headroom/essentials.conf", home);
    FILE *f = fopen(p, "r");
    if (!f) {
        fprintf(stderr, "headroom: cannot read %s: %s\n", p, strerror(errno));
        exit(1);  // without the list nothing would be known to be essential
    }
    while (fgets(line, sizeof line, f) && npats < MAXPAT) {
        char *s = line + strspn(line, " \t");
        s[strcspn(s, "\r\n")] = 0;
        for (size_t n = strlen(s); n && (s[n - 1] == ' ' || s[n - 1] == '\t'); n--) s[n - 1] = 0;
        if (*s && *s != '#') pats[npats++] = strdup(s);
    }
    fclose(f);
    if (!npats) {
        fprintf(stderr, "headroom: %s lists nothing\n", p);
        exit(1);
    }
}

// ─── classification ─────────────────────────────────────────────────────────

static bool starts(const char *s, const char *p) { return !strncmp(s, p, strlen(p)); }

// argv joined with spaces, or "" when it cannot be read.
static void args_of(pid_t pid, char *out, size_t cap) {
    static char buf[1 << 20];
    int mib[3] = {CTL_KERN, KERN_PROCARGS2, pid}, argc;
    size_t len = sizeof buf - 1;
    out[0] = 0;
    if (sysctl(mib, 3, buf, &len, NULL, 0) || len < sizeof argc) return;
    buf[len] = 0;
    memcpy(&argc, buf, sizeof argc);
    char *p = buf + sizeof argc, *end = buf + len;
    p += strlen(p);
    while (p < end && !*p) p++;
    size_t o = 0;
    for (int i = 0; i < argc && p < end && o + 1 < cap; i++) {
        o += (size_t)snprintf(out + o, cap - o, "%s%s", i ? " " : "", p);
        p += strlen(p) + 1;
    }
}

static void classify(Proc *p) {
    static char path[PROC_PIDPATHINFO_MAXSIZE], args[4096], apps[600];
    if (proc_pidpath(p->pid, path, sizeof path) <= 0) path[0] = 0;
    args_of(p->pid, args, sizeof args);
    // Simulators first: their processes sit under system-looking paths.
    p->simroot = starts(args, "launchd_sim");
    p->sim = p->simroot || strstr(path, "CoreSimulator");
    p->essential = false;
    if (p->pid == getpid()) { p->essential = true; return; }
    if (p->sim) return;
    for (int i = 0; i < npats; i++)
        if (strstr(path, pats[i]) || strstr(args, pats[i])) { p->essential = true; return; }
    // Compilers and test tools live in an app or in /Library but are neither.
    if (starts(path, "/Library/Developer/")) return;
    if (starts(path, "/Applications/Xcode")) {
        p->essential = strstr(path, "/Contents/MacOS/Xcode") != NULL;
        return;
    }
    snprintf(apps, sizeof apps, "%s/Applications/", home);
    p->essential = !path[0] || starts(path, "/Applications/") || starts(path, apps) ||
                   starts(path, "/System/") || starts(path, "/usr/libexec/") ||
                   starts(path, "/usr/sbin/") || starts(path, "/Library/");
}

static int bypid(const void *a, const void *b) {
    pid_t x = ((const Proc *)a)->pid, y = ((const Proc *)b)->pid;
    return (x > y) - (x < y);
}

static Proc *find(Proc *t, int n, pid_t pid) {
    Proc k = {.pid = pid};
    return bsearch(&k, t, (size_t)n, sizeof *t, bypid);
}

static bool is_tmux(pid_t pid) {
    char n[64];
    return proc_name(pid, n, sizeof n) > 0 && starts(n, "tmux");
}

// Read every process of this user; rates are over `dt` seconds since the last scan.
static void scan(double dt) {
    static pid_t pids[MAXP];
    Proc *t = old;
    old = cur;
    cur = t;
    nold = ncur;
    ncur = 0;
    int n = proc_listpids(PROC_UID_ONLY, getuid(), pids, sizeof pids) / (int)sizeof(pid_t);
    for (int i = 0; i < n && ncur < MAXP; i++) {
        struct proc_taskallinfo ti;
        if (pids[i] <= 1 || proc_pidinfo(pids[i], PROC_PIDTASKALLINFO, 0, &ti, sizeof ti) != sizeof ti) continue;
        Proc *p = &cur[ncur++];
        memset(p, 0, sizeof *p);
        p->pid = pids[i];
        p->ppid = (pid_t)ti.pbsd.pbi_ppid;
        p->pgid = (pid_t)ti.pbsd.pbi_pgid;
        p->start = ti.pbsd.pbi_start_tvsec * 1000000ull + ti.pbsd.pbi_start_tvusec;
        p->cpu = (ti.ptinfo.pti_total_user + ti.ptinfo.pti_total_system) * tb.numer / tb.denom;
        p->pri = ti.ptinfo.pti_priority;
    }
    qsort(cur, (size_t)ncur, sizeof *cur, bypid);
    for (int i = 0; i < ncur; i++) {
        Proc *p = &cur[i], *o = find(old, nold, p->pid);
        // Same process as last time? An exec keeps pid and start, so a process
        // is looked at again until it is 3 s old.
        bool same = o && o->start == p->start;
        if (same && time(NULL) - (time_t)(p->start / 1000000) > MIN_AGE + 2) {
            p->essential = o->essential;
            p->sim = o->sim;
            p->simroot = o->simroot;
        } else {
            classify(p);
        }
        if (same) { p->held = o->held; p->settled = o->settled; }
        uint64_t before = same ? o->cpu : 0;
        p->rate = dt > 0 && p->cpu > before && (same || nold) ? (double)(p->cpu - before) / 1e9 / dt : 0;
        if (!same && p->rate > ncpu) p->rate = 0;
    }
    // A job is everything below the last essential process or pane shell.
    for (int i = 0; i < ncur; i++) cur[i].root = -2;
    for (int i = 0; i < ncur; i++) {
        if (cur[i].root != -2) continue;
        int chain[64], c = 0, at = i, root = -2;
        while (c < 64) {
            Proc *p = &cur[at];
            if (p->root != -2) { root = p->root == -1 ? chain[c - 1] : p->root; break; }
            if (p->essential) {
                p->root = -1;
                if (c) root = chain[c - 1];
                break;
            }
            Proc *up = p->ppid > 1 ? find(cur, ncur, p->ppid) : NULL;
            // The shell a pane started with is where Mack or an agent types.
            if (up && up->essential && is_tmux(up->pid)) {
                p->essential = true;
                p->root = -1;
                if (c) root = chain[c - 1];
                break;
            }
            chain[c++] = at;
            if (!up || p->simroot) { root = at; break; }
            at = (int)(up - cur);
        }
        if (root < 0 && c) root = chain[c - 1];
        for (int k = 0; k < c; k++) cur[chain[k]].root = root;
    }
}

// ─── holding and letting back ───────────────────────────────────────────────

static void set_bg(Proc *p, bool on) {
    // The pid may have been reused since the scan: check before touching it.
    struct proc_bsdinfo b;
    if (proc_pidinfo(p->pid, PROC_PIDTBSDINFO, 0, &b, sizeof b) != sizeof b) return;
    if (b.pbi_start_tvsec * 1000000ull + b.pbi_start_tvusec != p->start) return;
    if (!setpriority(PRIO_DARWIN_PROCESS, (id_t)p->pid, on ? PRIO_DARWIN_BG : 0)) { p->held = on; p->settled = !on; }
}

static void save_state(void) {
    char p[700], tmp[720];
    snprintf(p, sizeof p, "%s/held", statedir);
    snprintf(tmp, sizeof tmp, "%s.tmp", p);
    FILE *f = fopen(tmp, "w");
    if (!f) return;
    for (int i = 0; i < njobs; i++)
        if (jobs[i].active)
            fprintf(f, "job %d %ld %.1f %s\n", jobs[i].pid, (long)jobs[i].since, jobs[i].demand, jobs[i].name);
    for (int i = 0; i < ncur; i++)
        if (cur[i].held) fprintf(f, "pid %d\n", cur[i].pid);
    fclose(f);
    rename(tmp, p);
}

// Clear background state from everything that has it without a held parent.
// A process forked while its parent was being let back inherits the state and
// is in no list; so is a daemon that left its job. Clearing is harmless for
// services launchd runs as Background: their priority does not come from this.
static int clear_strays(void) {
    int n = 0;
    for (int i = 0; i < ncur; i++) {
        Proc *p = &cur[i];
        if (p->held || p->settled || p->pri > 4) continue;
        set_bg(p, false);
        p->settled = true;
        n++;
    }
    return n;
}

// A run that died (kill -9, crash) left processes held: let them back. The
// file is written before anything is held, so it exists whenever that matters.
static void undo_last_run(void) {
    char p[700];
    struct stat st;
    snprintf(p, sizeof p, "%s/held", statedir);
    if (stat(p, &st) || !st.st_size) return;
    for (int i = 0; i < 3; i++) {
        scan(0);
        int n = clear_strays();
        if (n) say("cleared %d low-priority processes after a run that did not end cleanly", n);
        usleep(50000);
    }
    unlink(p);
    ncur = nold = 0;  // classified before the essentials were read
}

static Job *job_of(const Proc *root) {
    for (int i = 0; i < njobs; i++)
        if (jobs[i].pid == root->pid && jobs[i].start == root->start) return &jobs[i];
    return NULL;
}

static void job_name(const Proc *root, char *out, size_t cap) {
    char args[4096];
    args_of(root->pid, args, sizeof args);
    if (!args[0]) proc_name(root->pid, args, sizeof args);
    for (char *c = args; *c; c++)
        if ((unsigned char)*c < 32) *c = ' ';
    snprintf(out, cap, "%s", args);
}

static double job_rate(int root) {
    double r = 0;
    for (int i = 0; i < ncur; i++)
        if (cur[i].root == root) r += cur[i].rate;
    return r;
}

static void hold(int root, double rate) {
    Job *j = job_of(&cur[root]);
    if (!j) {
        if (njobs == (int)(sizeof jobs / sizeof *jobs)) return;
        j = &jobs[njobs++];
        memset(j, 0, sizeof *j);
        j->pid = cur[root].pid;
        j->start = cur[root].start;
        job_name(&cur[root], j->name, sizeof j->name);
    }
    if (j->ended && time(NULL) - j->ended > HOLD_MAX) j->hold = 0;  // long ago: start over
    j->hold = j->hold ? (j->hold * 2 > HOLD_MAX ? HOLD_MAX : j->hold * 2) : HOLD_MIN;
    j->demand = rate;
    j->since = time(NULL);
    j->active = true;
    save_state();
    int n = 0;
    for (int i = 0; i < ncur; i++)
        // Priority 4 and not ours: it chose background itself. Leave it alone.
        if (cur[i].root == root && !cur[i].held && cur[i].pri > 4) { set_bg(&cur[i], true); n++; }
    say("hold %d (%.1f cores, %d processes, at least %ds): %s", j->pid, rate, n, j->hold, j->name);
}

static void let_back(Job *j, const char *why) {
    int n = 0;
    for (int i = 0; i < ncur; i++)
        if (cur[i].held && cur[i].root >= 0 && job_of(&cur[cur[i].root]) == j) { set_bg(&cur[i], false); n++; }
    j->active = false;
    j->ended = time(NULL);
    say("let back %d (%d processes, %s): %s", j->pid, n, why, j->name);
}

// Bring the bookkeeping in line with the processes that exist now.
static bool reconcile(void) {
    bool changed = false;
    // What a held process starts inherits the state and belongs to its job.
    for (int pass = 0; pass < 4; pass++)
        for (int i = 0; i < ncur; i++) {
            Proc *p = &cur[i];
            if (p->held || p->root < 0) continue;
            Proc *up = p->ppid > 1 ? find(cur, ncur, p->ppid) : NULL;
            if (!up || !up->held || up->root != p->root) continue;
            if (p->pri > 4) set_bg(p, true);  // launchd_sim's children start fresh
            else p->held = true;
            changed = true;
        }
    for (int i = 0; i < ncur; i++) {
        Proc *p = &cur[i];
        if (!p->held) continue;
        Job *j = p->root >= 0 ? job_of(&cur[p->root]) : NULL;
        if (j && j->active) continue;
        if (p->root >= 0 && !j && njobs < (int)(sizeof jobs / sizeof *jobs)) {
            j = &jobs[njobs++];  // the job's top process exited: this is the new top
            memset(j, 0, sizeof *j);
            j->pid = cur[p->root].pid;
            j->start = cur[p->root].start;
            j->hold = HOLD_MIN;
            j->since = time(NULL);
            j->active = true;
            job_name(&cur[p->root], j->name, sizeof j->name);
        } else {
            set_bg(p, false);  // essential, or its job was let back
        }
        changed = true;
    }
    changed |= clear_strays() > 0;
    int w = 0;  // forget jobs that ended
    for (int i = 0; i < njobs; i++) {
        Proc *p = find(cur, ncur, jobs[i].pid);
        if (p && p->start == jobs[i].start) jobs[w++] = jobs[i];
        else changed = true;
    }
    njobs = w;
    return changed;
}

// ─── the loop ───────────────────────────────────────────────────────────────

// Share of performance-core time that was idle since the last call. The
// efficiency cores come first in the kernel's numbering.
static double perf_idle(void) {
    static uint64_t li, lt;
    natural_t n;
    processor_info_array_t info;
    mach_msg_type_number_t cnt;
    if (host_processor_info(mach_host_self(), PROCESSOR_CPU_LOAD_INFO, &n, &info, &cnt) != KERN_SUCCESS) return 1;
    static unsigned last[MAXCPU][CPU_STATE_MAX];
    processor_cpu_load_info_t l = (processor_cpu_load_info_t)info;
    li = lt = 0;
    for (natural_t c = 0; c < n && c < MAXCPU; c++)
        for (int s = 0; s < CPU_STATE_MAX; s++) {
            unsigned d = l[c].cpu_ticks[s] - last[c][s];
            last[c][s] = l[c].cpu_ticks[s];
            if ((int)c < ncpu - nperf) continue;
            lt += d;
            if (s == CPU_STATE_IDLE) li += d;
        }
    vm_deallocate(mach_task_self(), (vm_address_t)info, cnt * sizeof(integer_t));
    return lt ? (double)li / (double)lt : 1;
}

static double now_s(void) { return (double)clock_gettime_nsec_np(CLOCK_MONOTONIC) / 1e9; }

static int active_jobs(void) {
    int n = 0;
    for (int i = 0; i < njobs; i++) n += jobs[i].active;
    return n;
}

static void hold_biggest(double idle) {
    static bool seen[MAXP];
    memset(seen, 0, sizeof seen);
    // At a full stop the real demand is hidden in the run queue: hold all of it.
    double need = idle < 0.05 ? 1e9 : (AIM_FREE - idle) * nperf;
    time_t now = time(NULL);
    while (need > 0) {
        int best = -1;
        double most = BIG;
        for (int i = 0; i < ncur; i++) {
            if (cur[i].root != i || seen[i]) continue;
            Job *j = job_of(&cur[i]);
            if ((j && j->active) || now - (time_t)(cur[i].start / 1000000) < MIN_AGE) continue;
            double r = job_rate(i);
            if (r >= most) { most = r; best = i; }
        }
        if (best < 0) return;
        seen[best] = true;
        hold(best, most);
        need -= most;
    }
}

static void on_signal(int s) { (void)s; stop = 1; }

static int run(void) {
    signal(SIGTERM, on_signal);
    signal(SIGINT, on_signal);
    say("start: %d performance cores, %d essentials", nperf, npats);
    int busy = 0, calm = 0, linger = 0;
    double last = 0;
    perf_idle();
    while (!stop) {
        sleep(1);
        double idle = perf_idle();
        busy = idle < WANT_FREE ? busy + 1 : 0;
        calm = idle > ROOMY ? calm + 1 : 0;
        // With room and nothing held there is nothing to look at.
        if (active_jobs()) linger = LINGER;
        else if (linger) linger--;
        if (!busy && !linger) { last = 0; ncur = 0; continue; }
        double t = now_s();
        scan(last ? t - last : 0);
        // Low before we held anything: somebody else's choice, not a stray.
        if (!last) for (int i = 0; i < ncur; i++) cur[i].settled = true;
        bool changed = reconcile(), fresh = last > 0;
        last = t;
        if (busy >= SAT_TICKS && fresh) {
            int before = active_jobs();
            hold_biggest(idle);
            changed |= active_jobs() != before;
        }
        if (calm >= CALM_TICKS) {
            Job *pick = NULL;
            for (int i = 0; i < njobs; i++) {
                Job *j = &jobs[i];
                if (!j->active || time(NULL) - j->since < j->hold) continue;
                double asks = j->demand < MOST_ASKED ? j->demand : MOST_ASKED;
                if (asks > (idle - WANT_FREE) * nperf) continue;
                if (!pick || j->demand < pick->demand) pick = j;
            }
            if (pick) {
                char why[48];
                snprintf(why, sizeof why, "%.0f%% of performance cores free", idle * 100);
                let_back(pick, why);
                calm = CALM_TICKS - 4;  // see what this one does before the next
                changed = true;
            }
        }
        if (changed) save_state();
    }
    if (active_jobs() || linger) {
        scan(0);
        reconcile();
        for (int i = 0; i < njobs; i++)
            if (jobs[i].active) let_back(&jobs[i], "stopping");
        for (int i = 0; i < 4; i++) {  // forked while we were letting go
            usleep(50000);
            scan(0);
            clear_strays();
        }
    }
    save_state();
    return 0;
}

static int explain(void) {
    perf_idle();
    scan(0);
    double t = now_s();
    sleep(2);
    scan(now_s() - t);
    printf("performance cores idle: %.0f%%\n%-9s %5s %5s  %s\n", perf_idle() * 100, "", "cores", "procs", "job");
    for (int i = 0; i < ncur; i++) {
        bool ess = cur[i].root == -1;
        if (!ess && cur[i].root != i) continue;
        double r = ess ? cur[i].rate : job_rate(i);
        if (r < 0.03) continue;
        int n = 0;
        for (int k = 0; k < ncur; k++) n += !ess && cur[k].root == i;
        char name[96];
        job_name(&cur[i], name, sizeof name);
        printf("%-9s %5.2f %5d  %d %s\n", ess ? "essential" : "can yield", r, ess ? 1 : n, cur[i].pid, name);
    }
    return 0;
}

static int status(void) {
    char p[700], line[256];
    int n = 0, procs = 0;
    snprintf(p, sizeof p, "%s/held", statedir);
    FILE *f = fopen(p, "r");
    while (f && fgets(line, sizeof line, f)) {
        int pid, off = 0;
        long since;
        double d;
        if (sscanf(line, "job %d %ld %lf %n", &pid, &since, &d, &off) == 3) {
            printf("held %lds, wanted %.1f cores: %d %s", (long)time(NULL) - since, d, pid, line + off);
            n++;
        } else {
            procs++;
        }
    }
    if (f) fclose(f);
    if (n) printf("%d jobs, %d processes on the efficiency cores\n", n, procs);
    else printf("nothing is held back\n");
    printf("log: %s/headroom.log\n", statedir);
    return 0;
}

int main(int argc, char **argv) {
    struct passwd *pw = getpwuid(getuid());
    const char *h = getenv("HOME");
    snprintf(home, sizeof home, "%s", h && *h ? h : pw->pw_dir);
    snprintf(statedir, sizeof statedir, "%s/.local/state/headroom", home);
    size_t s = sizeof(int);
    mach_timebase_info(&tb);
    if (sysctlbyname("hw.logicalcpu", &ncpu, &s, NULL, 0) || (s = sizeof(int), sysctlbyname("hw.perflevel0.logicalcpu", &nperf, &s, NULL, 0))) {
        fprintf(stderr, "headroom: needs a Mac with performance and efficiency cores\n");
        return 1;
    }
    const char *cmd = argc > 1 ? argv[1] : "status";
    if (!strcmp(cmd, "status")) return status();
    if (!strcmp(cmd, "run")) { mkdir(statedir, 0755); undo_last_run(); load_conf(); return run(); }
    if (!strcmp(cmd, "explain")) { load_conf(); return explain(); }
    fprintf(stderr, "usage: headroom status | explain | run\n");
    return 2;
}
