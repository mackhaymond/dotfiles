# agent-topic-drift.awk — lexical topic-drift PRE-FILTER for agent tab titles.
#
# Claude Code names a conversation once (ai-title, end of the first turn) and
# essentially never again, so a session that wanders from "fix the parser" to
# "port the watcher to rust" keeps the parser title all day. This decides, per
# submitted prompt and with no model call, whether the label should be
# QUESTIONED. It is a cheap gate, not the verdict: lexical overlap also misses
# same-task follow-ups that share no words (proofing rounds, logistics), so
# when it fires ("a retitle") agent-tab-indicator.sh has a model JUDGE: keep
# the label, or name what the tab is for. See docs/agent-tab-indicator.md,
# "Renames and topic drift". Standalone so an offline calibration replay drives
# the exact code.
#
# Invocation (BWK awk compatible: macOS /usr/bin/awk, no gensub/asort/
# IGNORECASE/\<). RUN IT UNDER LC_ALL=C: macOS awk slices bytes with substr
# but decodes UTF-8 in tolower/match under a UTF-8 locale, and exits 2 on a
# cut that split a character. Cuts here also drop a trailing incomplete UTF-8
# sequence, so every text this writes stays valid UTF-8.
#   LC_ALL=C DRIFT_...=... awk -v now=<epoch> -v state_out=<tmpfile>
#       [-v strikes_needed=3 ...] -f agent-topic-drift.awk <state|/dev/null>
# Text comes through ENVIRON, never -v: -v processes backslash escapes.
#   DRIFT_PROMPT        the prompt ("" with DRIFT_JOB or DRIFT_FORCE)
#   DRIFT_TITLE         the current title: seeds the bag of a fresh state
#   DRIFT_CUSTOM        the latest /rename of Mack's (never a title Claude Code
#                       wrote by itself); "" may mean its line is out of reach
#   DRIFT_NO_RENAME=1   the hook looked: there is none
#   DRIFT_AI            the latest ai-title
#   DRIFT_JOB           the agent's own words for the job it just took on
#   DRIFT_SPAWN         the task agent-spawn gave this tab
#   DRIFT_FORCE=1       judge the label now, whatever the prompt (recheck)
# The full new state is ALWAYS written to state_out (the caller mv's it over
# the old file). stdout is one verdict line; it contains RETITLE exactly when
# a retitle fired (the hook keys on that to record retitle_prev).
#
# Model:
#   W     = unique content words of the prompt's first max_chars bytes, after
#           <pasted_content …>…</pasted_content> blocks are cut out (an
#           unterminated one runs to the end): lowercased, split on
#           non-alphanumerics, <3-char / numeric / stopword tokens dropped,
#           crude suffix stemming
#   bag   = union of the last `keep` on-topic word sets, seeded with the
#           title's words on first use and reseeded on a /rename
#   overlap = |W ∩ bag| / |W|
# Skipped: text that is not the user's goal (NOGOAL below: tags, slash
# commands, peers, machine-made turns) and anything with fewer than min_words
# content words ("yes", "do it", "lgtm" — most prompts). The rest is
# "substantive". What fires a retitle:
#   DRIFT    overlap < drift_t is a strike, +1 more if the prompt has a pivot
#            phrase ("switching gears" & co.); at or above it the strikes reset.
#            Enough strikes, past the first substantive prompt and outside the
#            cooldown, fire, and the bag restarts from the drifted prompts.
#   CHECK    every check_every substantive prompts, at most one per cooldown,
#            whatever the overlap: a bag that moves along with the conversation
#            never notices a slow walk away from the label, nor a label that
#            was bad from the start. Never over a /rename.
#   JOB      a new DRIFT_JOB, whatever the cooldown: the best evidence there is
#            of what the tab is for. Over a /rename it is only noted.
#   FORCE    asked for by hand, and the upgrade of an old state (see `task`).
#
# State file: line-oriented "key<TAB>value", first line "v<TAB>1". A missing
# header reads as a fresh state; unparseable lines are dropped. Lists have one
# line per entry, oldest first.
#   turns strikes retitle_at          integers
#   drift_at                          when a DRIFT last fired: its own cooldown,
#                                     so a check never holds one back
#   since                             substantive prompts since the last retitle
#   asked                             how often the judge was asked
#   first <text>                      the first substantive prompt (a spawned
#                                     tab: its spawn task)
#   recent <text>                     list: the last 6 substantive prompts
#   past <text>, stride, left         list: up to 6 of the older ones (past_push)
#   job <text>                        list: the jobs the agent said it took on,
#                                     the first and the last 5
#   task, task_at                     a state from before 2026-12-31 has these
#                                     instead: read as a job, judged at once
#   bag <words>                       list: one word set per on-topic prompt
#   cand <words>                      list: the drifted prompts since the last
#                                     on-topic one
#   seen_custom, seen_ai              the /rename and the ai-title last seen
#                                     (their lines can fall out of the hook's
#                                     64KB transcript tail; this is the fallback)
#   retitle_raw                       THE BRIEF the judge reads (see brief)
#   retitle_custom                    the /rename in force when it was made
#   retitle_prev                      the label on screen then; appended by the
#                                     HOOK, carried through here, cleared by
#                                     the next retitle

function trim(s) {
    gsub(/^[ ]+/, "", s); gsub(/[ ]+$/, "", s)
    return s
}

# One line, no control characters, single spaces.
function clean(s) {
    gsub(/[\001-\037\177]/, " ", s)
    gsub(/  +/, " ", s)
    return trim(s)
}

# Drop a trailing INCOMPLETE UTF-8 sequence (what a byte cut leaves behind).
# Byte classes need LC_ALL=C.
function utf8_trim(s,    n, k, c, need) {
    n = length(s)
    k = 0
    while (k < 3 && k < n && substr(s, n - k, 1) ~ /[\200-\277]/) k++
    if (k >= n) return s
    c = substr(s, n - k, 1)
    if (c ~ /[\360-\367]/) need = 4
    else if (c ~ /[\340-\357]/) need = 3
    else if (c ~ /[\300-\337]/) need = 2
    else return (k > 0 && c !~ /[\200-\377]/) ? substr(s, 1, n - k) : s
    return (k + 1 < need) ? substr(s, 1, n - k - 1) : s
}

# First n bytes, backed off to a word boundary when one is in reach, never
# ending mid-character.
function cut(s, n,    t) {
    if (length(s) <= n) return s
    t = substr(s, 1, n)
    if (match(t, / [^ ]*$/) && RSTART > n / 2) t = substr(t, 1, RSTART - 1)
    return utf8_trim(t)
}

# Cut out <pasted_content …>…</pasted_content> blocks; an unterminated one
# runs to the end. A paste is material, not the user's goal.
function strip_pasted(s,    i, j, rest, out) {
    out = ""
    while ((i = index(s, "<pasted_content")) > 0) {
        out = out substr(s, 1, i - 1) " "
        rest = substr(s, i)
        j = index(rest, "</pasted_content>")
        if (j == 0) { s = ""; break }
        s = substr(rest, j + 17)
    }
    return out s
}

function stem(w,    n) {
    n = length(w)
    if (n - 3 >= 4 && substr(w, n - 2) == "ing") return substr(w, 1, n - 3)
    if (n - 2 >= 4 && substr(w, n - 1) == "ed") return substr(w, 1, n - 2)
    if (n - 2 >= 4 && substr(w, n - 1) == "es") return substr(w, 1, n - 2)
    if (n - 1 >= 4 && substr(w, n) == "s" && substr(w, n - 1, 1) != "s") return substr(w, 1, n - 1)
    return w
}

# Unique content words of s, space-joined (first-seen order); count in NW.
function words(s,    raw, n, i, t, st, seen, out) {
    NW = 0
    out = ""
    s = tolower(s)
    n = split(s, raw, /[^a-z0-9]+/)
    for (i = 1; i <= n; i++) {
        t = raw[i]
        if (length(t) < 3 || t ~ /^[0-9]+$/ || (t in STOP)) continue
        st = stem(t)
        if (length(st) < 3 || (st in STOP) || (st in seen)) continue
        seen[st] = 1
        out = out (NW ? " " : "") st
        NW++
    }
    return out
}

# Append v to the list a of n entries; past max, the entry at `from` goes.
# Returns the new length.
function push(a, n, v, max, from,    i) {
    a[++n] = v
    while (n > max) {
        for (i = from; i < n; i++) a[i] = a[i + 1]
        delete a[n--]
    }
    return n
}

function bag_push(w) {
    if (w != "") NBAG = push(BAG, NBAG, w, keep, 1)
}

function bag_reset(w) {
    split("", BAG); NBAG = 0
    bag_push(w)
}

# Back on topic: the drift so far counts for nothing.
function strikes_reset() {
    strikes = 0
    split("", CAND); NCAND = 0
}

# A long conversation in few lines: of the messages that leave `recent`, every
# stride-th is kept; at 7, every other one goes and the stride doubles, so the
# 6 at most always cover the whole of it evenly.
function past_push(t,    i, n) {
    if (stride < 1) stride = 1
    if (left++ % stride) return
    PAST[++NPAST] = cut(t, 100)
    if (NPAST <= 6) return
    n = 0
    for (i = 1; i <= NPAST; i += 2) PAST[++n] = PAST[i]
    while (NPAST > n) delete PAST[NPAST--]
    stride *= 2
}

# 1 if it is a new job, not the last one said again. The first stays: what the
# tab was made for.
function job_push(t) {
    if (t == "" || (NJOB && JOB[NJOB] == t)) return 0
    NJOB = push(JOB, NJOB, t, 6, 2)
    return 1
}

# A /rename as words (as the hook's custom_words): a slug's - and _ are spaces.
function custom_words(t) {
    if (index(t, " ") == 0) gsub(/[-_]+/, " ", t)
    return t
}

function part(s, label, text) {
    return s (s == "" ? "" : " || ") label ": " text
}

function joined(a, n,    i, s) {
    for (i = 1; i <= n; i++) s = s (i > 1 ? " | " : "") a[i]
    return s
}

# The conversation in short, one line: what the judge reads (the condense
# worker breaks it into lines at " || "). The whole of it and not just what set
# the retitle off: the latest messages alone can't say whether the big thing
# the tab is for has changed.
function brief(    i, s, short) {
    if (first != "") s = part(s, "First message", cut(first, 300))
    # (A spawned tab's ai-title is made from agent-spawn's pointer.)
    if (seen_ai != "" && spawn == "") s = part(s, "Title given at the start", cut(seen_ai, 80))
    if (seen_custom != "") s = part(s, "A name the user once gave this tab", cut(custom_words(seen_custom), 80))
    for (i = 1; i <= NJOB; i++) short[i] = cut(JOB[i], 160)
    if (NJOB) s = part(s, "Jobs the agent took on, oldest first", joined(short, NJOB))
    if (NPAST) s = part(s, "Messages from in between, spread over the conversation", joined(PAST, NPAST))
    if (NRECENT) s = part(s, "The user's latest messages, oldest first", joined(RECENT, NRECENT))
    return s
}

# Fire: hand the brief to the judge. The hook appends the label on screen.
function retitle(why) {
    retitle_raw = brief()
    # The label began as a guess from the first message (or the ai-title, made
    # from it too), so the first two judges may better it freely. After them
    # it is settled.
    if (asked++ < 2 && seen_custom == "") retitle_raw = retitle_raw " || The current label is a first guess, made from the first message alone."
    retitle_at = now
    # (An empty DRIFT_CUSTOM is not "none": its line may be out of the tail.)
    retitle_custom = (custom != "") ? custom : seen_custom
    retitle_prev = ""
    since = 0
    verdict = verdict " RETITLE" why
}

# The tab shows Mack's /rename: there is one, and no retitle came after it.
function rename_shows() {
    return seen_custom != "" && (retitle_raw == "" || retitle_custom != seen_custom)
}

# Not the user's goal: a tag, a slash command, a peer, a machine-made turn.
function no_goal(p,    i) {
    if (p == "") return 1
    for (i = 1; i <= NNOGOAL; i++) if (index(p, NOGOAL[i]) == 1) return 1
    return 0
}

function has_pivot(s,    i) {
    s = tolower(s)
    for (i = 1; i <= NPIVOT; i++) if (index(s, PIVOT[i])) return 1
    return 0
}

# The share of the n words w that are in the bag; 1 when the bag is empty.
function overlap(w, n,    i, j, m, a, inbag, hit) {
    if (!NBAG) return 1
    for (i = 1; i <= NBAG; i++) {
        m = split(BAG[i], a, / /)
        for (j = 1; j <= m; j++) inbag[a[j]] = 1
    }
    m = split(w, a, / /)
    for (j = 1; j <= m; j++) if (a[j] in inbag) hit++
    return hit / n
}

# One substantive prompt p; w its n content words, from its first part `head`.
function substantive(p, head, w, n,    ov, i) {
    turns++
    since++
    # (The first message has its own line.)
    if (NRECENT == 6 && RECENT[1] != cut(first, 160)) past_push(RECENT[1])
    NRECENT = push(RECENT, NRECENT, cut(p, 160), 6, 1)
    # (Not in a state from before `first`: this is not its first.)
    if (first == "" && turns == 1) first = cut(p, 300)

    ov = overlap(w, n)
    if (ov >= drift_t) {
        bag_push(w)
        strikes_reset()
        verdict = verdict sprintf("on %.2f", ov)
    } else {
        strikes += 1 + has_pivot(head)
        if (strikes > strikes_needed + 3) strikes = strikes_needed + 3
        NCAND = push(CAND, NCAND, w, 3, 1)
        verdict = verdict sprintf("drift %.2f strikes=%d", ov, strikes)
        if (strikes >= strikes_needed && turns >= min_turn && now - drift_at >= cooldown) {
            retitle()
            drift_at = now
            bag_reset()
            for (i = 1; i <= NCAND; i++) bag_push(CAND[i])
            strikes_reset()
        }
    }
    if (since >= check_every && turns >= min_turn && now - retitle_at >= cooldown && seen_custom == "") retitle(" check")
}

function put_int(k, v) { if (v) printf "%s\t%d\n", k, v > state_out }

function put(k, v) { if (v != "") printf "%s\t%s\n", k, v > state_out }

function put_list(k, a, n,    i) {
    for (i = 1; i <= n; i++) printf "%s\t%s\n", k, a[i] > state_out
}

function save() {
    printf "v\t1\nturns\t%d\nstrikes\t%d\nretitle_at\t%d\n", turns, strikes, retitle_at > state_out
    put_int("drift_at", drift_at)
    put_int("asked", asked)
    put_int("since", since)
    put("seen_custom", seen_custom)
    put("seen_ai", seen_ai)
    put("retitle_raw", retitle_raw)
    put("retitle_custom", retitle_custom)
    put("retitle_prev", retitle_prev)
    put("first", first)
    put_list("job", JOB, NJOB)
    put_list("bag", BAG, NBAG)
    put_list("past", PAST, NPAST)
    if (left) printf "stride\t%d\nleft\t%d\n", stride, left > state_out
    put_list("recent", RECENT, NRECENT)
    put_list("cand", CAND, NCAND)
    close(state_out)
}

function int_or0(v) { return (v ~ /^[0-9]+$/) ? v + 0 : 0 }

function oneline(s) { gsub(/[\t\r\n]/, " ", s); return s }

BEGIN {
    FS = "\t"
    if (min_words == "") min_words = 4
    if (drift_t == "") drift_t = 0.15
    if (strikes_needed == "") strikes_needed = 3
    if (keep == "") keep = 6
    if (cooldown == "") cooldown = 1200
    if (min_turn == "") min_turn = 2
    if (max_chars == "") max_chars = 600
    if (check_every == "") check_every = 4
    min_words += 0; drift_t += 0; strikes_needed += 0; keep += 0
    cooldown += 0; min_turn += 0; max_chars += 0; check_every += 0; now += 0
    if (keep < 1) keep = 1

    # Common English function words plus the casual filler prompts are made
    # of. Generous on purpose: a filler word left in matches across topics
    # (false on-topic) and pads unrelated prompts (false drift) alike.
    sw = "the a an and or but nor not no yes yeah yep yup nope ok okay oke " \
         "is are was were be been being am do does did done doing doesn don didn " \
         "have has had having will wont won shall may might must can cant could couldn " \
         "should shouldn would wouldn isn aren wasn weren haven hasn hadn " \
         "i me my mine myself we us our ours you your yours yourself he him his " \
         "she her hers it its itself they them their theirs this that these those " \
         "what which who whom whose when where why how whats thats theres heres " \
         "there here then than too very so such only own same other others " \
         "all any both each few more most some many much lot lots bit " \
         "of to in on at by for with from into onto out over under up down off " \
         "about above below again further once between through during before after " \
         "until while because since though although unless whether either neither " \
         "if else also just really like maybe still now even ever never always " \
         "already yet soon later again anyway anyways though tho " \
         "lowk lowkey idk lol lmao omg btw imo tbh fyi pls plz please thx thanks " \
         "thank ty gonna wanna gotta kinda sorta basically actually literally " \
         "probably definitely totally pretty quite rather fine sure cool nice good " \
         "great awesome perfect right well okay alright hmm hey hi hello " \
         "thing things stuff something anything everything nothing someone " \
         "way ways one ones two three first second next last new old " \
         "want wants need needs make makes made let lets get gets got getting " \
         "see sees saw seen look looks looking think thinks thought know knows " \
         "knew try tries tried trying use uses used using work works worked working " \
         "go goes going went come comes came put puts take takes took give gives " \
         "keep keeps tell said say says ask asked check checks run runs " \
         "can could should would able also back still sure yes " \
         "ill ive im id youre youve youll theyre weve dont doesnt didnt cant " \
         "isnt arent wasnt werent wont wouldnt shouldnt couldnt havent hasnt " \
         "help day today currently " \
         "add fix change update remove create implement write show set find " \
         "file files code wrong broken bug bugs issue issues problem problems " \
         "switch gear gears unrelated topic task another plan plans separate " \
         "question note " \
         "same different instead rest part whole kind sort etc via per " \
         "vs versus unable"
    n = split(sw, swa, / +/)
    for (i = 1; i <= n; i++) if (swa[i] != "") STOP[swa[i]] = 1

    NPIVOT = split("switching gears|switch gears|unrelated|different question|different topic|new task|another thing|change of plans|separate question|on another note|new topic|something else|different thing", PIVOT, /\|/)

    # How a prompt that is not the user's goal begins: system tags, slash
    # commands, peers, agent-pause.py's broadcasts, agent-spawn's pointer and
    # wakes, a subagent's hand-back, the harness's own turns, a tab back from
    # sleep or a snooze, a compaction.
    NNOGOAL = split("<|/|[message from @|[pause key]|[task from @|[agent-spawn] |Another Claude session sent a message:|Stop hook feedback:|[Request interrupted by user|catch me up (sent automatically:|This session is being continued from a previous conversation", NOGOAL, /\|/)

    # A fresh state: everything else starts at 0 or empty.
    asked = -1; stride = 1
}

# With no header nothing is read: a fresh state.
NR == 1 { ok = ($0 == "v\t1"); next }
!ok { next }
{
    k = $1
    v = (length($0) > length(k)) ? substr($0, length(k) + 2) : ""
    if (k == "turns") turns = int_or0(v)
    else if (k == "strikes") strikes = int_or0(v)
    else if (k == "retitle_at") retitle_at = int_or0(v)
    else if (k == "drift_at") drift_at = int_or0(v)
    else if (k == "since") since = int_or0(v)
    else if (k == "asked") asked = int_or0(v)
    else if (k == "stride") stride = int_or0(v)
    else if (k == "left") left = int_or0(v)
    else if (k == "seen_custom") seen_custom = v
    else if (k == "seen_ai") seen_ai = v
    else if (k == "retitle_raw") retitle_raw = v
    else if (k == "retitle_custom") retitle_custom = v
    else if (k == "retitle_prev") retitle_prev = v
    else if (k == "first") first = v
    else if (k == "recent") { if (v != "") NRECENT = push(RECENT, NRECENT, v, 6, 1) }
    else if (k == "past") PAST[++NPAST] = v
    else if (k == "job") job_push(v)
    else if (k == "task") { job_push(v); oldtask = 1 }
    else if (k == "task_at") { if (int_or0(v) < retitle_at) oldtask = 0 }
    else if (k == "bag") { if (v ~ /^[a-z0-9 ]+$/) bag_push(v) }
    else if (k == "cand") {
        sub(/\t.*/, "", v)   # (before 2026-12-31: words, tab, the prompt)
        if (v ~ /^[a-z0-9 ]+$/ && NCAND < 3) CAND[++NCAND] = v
    }
}

END {
    # (A state from before `asked`: settled if it was ever judged, or titled
    # by its task: neither label is a guess from the first message.)
    if (asked < 0) asked = (retitle_at || oldtask) ? 2 : 0

    custom = oneline(ENVIRON["DRIFT_CUSTOM"])
    if (ENVIRON["DRIFT_NO_RENAME"] == "1") custom = seen_custom = ""
    if (ENVIRON["DRIFT_AI"] != "") seen_ai = oneline(ENVIRON["DRIFT_AI"])
    spawn = clean(ENVIRON["DRIFT_SPAWN"])
    if (spawn != "") first = cut(spawn, 300)

    if (!ok) {
        bag_reset(words(ENVIRON["DRIFT_TITLE"]))
        seen_custom = custom
    } else if (custom != "" && custom != seen_custom) {
        # The user renamed (/rename): anchor to their own naming from here.
        bag_reset(words(custom))
        strikes_reset()
        seen_custom = custom
        verdict = "renamed "
    }

    p = clean(strip_pasted(ENVIRON["DRIFT_PROMPT"]))
    sub(/^(\302\240| )+/, "", p)
    if (ENVIRON["DRIFT_JOB"] != "") {
        verdict = verdict "job"
        if (job_push(cut(clean(ENVIRON["DRIFT_JOB"]), 200)) && seen_custom == "") retitle()
    } else if (no_goal(p)) {
        verdict = verdict "skip tag"
        # A conversation opened by nothing but a paste (Kite and the voice
        # agent send Mack's words that way): that is its first message.
        if (p == "" && first == "" && turns == 0) {
            p = ENVIRON["DRIFT_PROMPT"]
            gsub(/<\/?pasted_content[^>]*>/, " ", p)
            first = cut(clean(p), 300)
        }
    } else {
        head = utf8_trim(substr(p, 1, max_chars))
        W = words(head)
        if (NW >= min_words) substantive(p, head, W, NW)
        else {
            verdict = verdict "skip short " NW
            # ("who's pinning cpu?" still says what a tab was opened for.)
            if (first == "" && turns == 0 && NW >= 2) first = cut(p, 300)
        }
    }

    # THE UPGRADE of a state whose `task` was the tab's title. A task titles
    # nothing now, so without this the tab would fall back to an older title:
    # the judge gets the label on screen instead.
    if (oldtask && verdict !~ /RETITLE/ && !rename_shows()) retitle()
    # ASKED FOR (the hook's recheck mode). Marked with the time: the same brief
    # asked again is a new question.
    if (ENVIRON["DRIFT_FORCE"] == "1" && ok && brief() != "" && !rename_shows()) {
        retitle()
        retitle_raw = retitle_raw " || Judged by hand at " now
    }

    if (state_out != "") save()
    print verdict
}
