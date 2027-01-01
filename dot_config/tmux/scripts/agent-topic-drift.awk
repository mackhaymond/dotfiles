# agent-topic-drift.awk — lexical topic-drift PRE-FILTER for agent tab titles.
#
# Claude Code names a conversation once (ai-title, end of the first turn) and
# essentially never again, so a session that wanders from "fix the parser" to
# "port the watcher to rust" keeps the parser title all day. This decides,
# per submitted prompt and with no model call, whether the conversation's
# goal MAY have moved. It is a cheap gate, not the verdict: lexical overlap
# also misses same-task follow-ups that share no words (proofing rounds,
# logistics), so when it fires agent-tab-indicator.sh asks the condenser to
# JUDGE — keep the current label or name the new task. See
# docs/agent-tab-indicator.md, "Renames and topic drift". Standalone so an
# offline calibration replay drives the exact code.
#
# Invocation (BWK awk compatible: macOS /usr/bin/awk, no gensub/asort/
# IGNORECASE/\<). RUN IT UNDER LC_ALL=C: macOS awk slices bytes with substr
# but decodes UTF-8 in tolower/match under a UTF-8 locale, and exits 2 on a
# cut that split a character. Cuts here also drop a trailing incomplete UTF-8
# sequence, so every text this writes stays valid UTF-8.
#   LC_ALL=C DRIFT_PROMPT=<prompt> DRIFT_TITLE=<current title, seeds a fresh
#   state> [DRIFT_CUSTOM=<latest /rename title>] [DRIFT_AI=<latest ai-title>]
#   [DRIFT_JOB=<the agent's own words for the job it just took on>]
#   [DRIFT_SPAWN=<the task agent-spawn gave this tab>]
#   (DRIFT_CUSTOM: a /rename of Mack's only, never a title Claude Code wrote
#   by itself) [DRIFT_NO_RENAME=1: the hook looked, there is none]
#   [DRIFT_FORCE=1: judge the label now, whatever the prompt (recheck)]
#   awk -v now=<epoch> -v state_out=<tmpfile> [-v strikes_needed=3 ...]
#       -f agent-topic-drift.awk <state|/dev/null>
# Text comes through ENVIRON, never -v: -v processes backslash escapes.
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
#   bag   = union of the last `keep` on-topic word sets (a ring), seeded with
#           the title's words on first use and reseeded on a /rename
#   overlap = |W ∩ bag| / |W|
# Prompts that carry no goal are skipped outright (after a left trim):
# system/tag text ('<…'), slash commands ('/…'), peer agents ('[message from
# @…'), pause-key broadcasts ('[pause key] PAUSE NOW…' / '[pause key]
# RESUME…', agent-pause.py: 2 of the first 13 live retitles were these),
# compaction continuations ('This session is being continued from a
# previous conversation…'), machine-made turns that are not Mack's goal
# (agent-spawn task pointers '[task from @…', '[agent-spawn] …' wakes, a
# subagent's hand-back 'Another Claude session sent a message: …', the
# harness's 'Stop hook feedback: …' and '[Request interrupted by user…', the
# 'catch me up (sent automatically: …' of a tab back from sleep or a snooze), and anything with fewer than min_words
# content words ("yes", "do it", "lgtm" — most prompts).
# overlap >= drift_t: on topic — W joins the ring, strikes and candidates
# reset. Below: a strike, +1 more if the drifted prompt has a pivot phrase
# ("switching gears" & co.), and the prompt's words are kept as a candidate.
# Enough strikes, past the first substantive turn and outside the cooldown,
# fire a retitle and the ring restarts from the candidates' words. And every
# `check_every` (4) substantive prompts, on topic or not and at most one per
# cooldown, the REGULAR CHECK fires one too: overlap with a bag that moves
# along with the conversation never notices a slow walk away from the label,
# nor a label that was bad from the start. A tab Mack renamed gets no regular check. A new job (DRIFT_JOB, a
# run with no prompt) fires one as well, whatever the cooldown: it is the best
# evidence there is of what the tab is for. Over a rename it is only noted.
# Every retitle hands the judge the same BRIEF, the whole conversation in short
# and not just what set it off: the label names the big thing the tab is for,
# and the latest messages alone can't say whether that has changed.
#
# State file: line-oriented "key<TAB>value", first line "v<TAB>1". A missing
# header reads as a fresh state; unparseable lines are dropped.
#   turns strikes retitle_at          integers
#   drift_at                          when a DRIFT last fired: its cooldown, so
#                                     a regular check never holds one back
#   since                             substantive prompts since the last retitle
#   asked                             how often the judge was asked: the
#                                     label is a first guess for the first two
#   recent <text>                     the last 6 of them, oldest first
#   past   <text>                     up to 6 more, spread evenly over all that
#                                     left `recent` (stride, left: every
#                                     stride-th of the `left` so far)
#   seen_custom                       the /rename title last seen
#   seen_ai                           the ai-title last seen (the transcript's
#                                     title lines can fall out of the hook's
#                                     64KB tail; this is the fallback)
#   retitle_raw                       THE BRIEF the condenser judges the label
#                                     by (see brief(): how the conversation
#                                     began, a /rename it left, its jobs, messages
#                                     from in between, the latest ones)
#   retitle_custom                    /rename title in force when it fired
#   retitle_prev                      label shown when retitle fired; appended
#                                     by the HOOK after a RETITLE verdict,
#                                     carried through here, cleared on the next
#   first <text>                      the conversation's first substantive
#                                     prompt (a spawned tab: its spawn task)
#   job   <text>                      the jobs the agent said it took on
#                                     (`agent-time start "<what>"`, DRIFT_JOB):
#                                     the first and the last 5, oldest first.
#                                     A state from before 2026-12-31 has one
#                                     `task` instead (and its `task_at`), read
#                                     as a job and judged at once
#   bag   <words>                     one per ring slot, oldest first
#   cand  <words>                     drifted prompts since the last on-topic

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

function ring_push(w) {
    if (w == "") return
    BAG[++NBAG] = w
    while (NBAG > keep) ring_shift()
}

function ring_shift(    i) {
    for (i = 1; i < NBAG; i++) BAG[i] = BAG[i + 1]
    delete BAG[NBAG]
    NBAG--
}

function ring_reset(w) {
    split("", BAG); NBAG = 0
    ring_push(w)
}

function cands_reset() {
    split("", CW); NC = 0
}

function cand_push(w,    i) {
    CW[++NC] = w
    while (NC > 3) {
        for (i = 1; i < NC; i++) CW[i] = CW[i + 1]
        delete CW[NC]; NC--
    }
}

# A long conversation in few lines: of the messages that leave `recent`, every
# stride-th is kept; at 7, every other one goes and the stride doubles, so the
# 6 at most always cover the whole of it evenly.
function past_push(t,    i, n) {
    if (stride < 1) stride = 1
    if (left++ % stride) return
    PT[++NP] = cut(t, 100)
    if (NP <= 6) return
    n = 0
    for (i = 1; i <= NP; i += 2) PT[++n] = PT[i]
    while (NP > n) delete PT[NP--]
    stride *= 2
}
# A /rename as words (as the hook's custom_words): a slug's - and _ are spaces.
function custom_words(t) {
    if (index(t, " ") == 0) gsub(/[-_]+/, " ", t)
    return t
}
# The last 6 substantive prompts, oldest first, for the brief.
function recent_push(t,    i) {
    if (t == "") return
    RT[++NR_] = t
    while (NR_ > 6) {
        for (i = 1; i < NR_; i++) RT[i] = RT[i + 1]
        delete RT[NR_]; NR_--
    }
}

# A job, unless it is the last one said again. Keeps the first and the last 5:
# what the tab was made for, and what it does now.
function job_push(t,    i) {
    if (t == "" || (NJ && JB[NJ] == t)) return 0
    JB[++NJ] = t
    while (NJ > 6) {
        for (i = 2; i < NJ; i++) JB[i] = JB[i + 1]
        delete JB[NJ]; NJ--
    }
    return 1
}

# The conversation in short, one line: what the judge reads (the condense
# worker breaks it into lines at " || ").
function brief(    i, s) {
    s = ""
    if (first != "") s = "First message: " cut(first, 300)
    # (A spawned tab's ai-title is made from agent-spawn's pointer.)
    if (seen_ai != "" && spawn == "") s = s (s == "" ? "" : " || ") "Title given at the start: " cut(seen_ai, 80)
    if (seen_custom != "") s = s (s == "" ? "" : " || ") "A name the user once gave this tab: " cut(custom_words(seen_custom), 80)
    if (NJ) {
        s = s (s == "" ? "" : " || ") "Jobs the agent took on, oldest first: "
        for (i = 1; i <= NJ; i++) s = s (i > 1 ? " | " : "") cut(JB[i], 160)
    }
    if (NP) {
        s = s (s == "" ? "" : " || ") "Messages from in between, spread over the conversation: "
        for (i = 1; i <= NP; i++) s = s (i > 1 ? " | " : "") PT[i]
    }
    if (NR_) {
        s = s (s == "" ? "" : " || ") "The user's latest messages, oldest first: "
        for (i = 1; i <= NR_; i++) s = s (i > 1 ? " | " : "") RT[i]
    }
    return s
}

# Hand the brief to the judge. The hook appends the label on screen.
function retitle() {
    retitle_raw = brief()
    # The label began as a guess from the first message (or the ai-title, made
    # from it too), so the first two judges may better it freely. After them
    # it is settled.
    if (asked++ < 2 && seen_custom == "") retitle_raw = retitle_raw " || The current label is a first guess, made from the first message alone."
    retitle_at = now
    # The rename in force now. An empty DRIFT_CUSTOM (its line fell out of
    # the hook's tail) is not "none".
    retitle_custom = (custom != "") ? custom : seen_custom
    retitle_prev = ""
    since = 0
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

    PIVOTS = "switching gears|switch gears|unrelated|different question|different topic|new task|another thing|change of plans|separate question|on another note|new topic|something else|different thing"
    NPIV = split(PIVOTS, PIV, /\|/)

    ok = 0; bad = 0
    turns = 0; strikes = 0; retitle_at = 0; drift_at = 0; since = 0; asked = -1
    seen_custom = ""; seen_ai = ""
    retitle_raw = ""; retitle_custom = ""; retitle_prev = ""
    first = ""
    NBAG = 0; NC = 0; NR_ = 0; NJ = 0; NP = 0; stride = 1; left = 0
}

NR == 1 { if ($0 == "v\t1") ok = 1; else bad = 1; next }
bad { next }
{
    k = $1
    v = (length($0) > length(k)) ? substr($0, length(k) + 2) : ""
    if (k == "turns") turns = int_or0(v)
    else if (k == "strikes") strikes = int_or0(v)
    else if (k == "retitle_at") retitle_at = int_or0(v)
    else if (k == "drift_at") drift_at = int_or0(v)
    else if (k == "since") since = int_or0(v)
    else if (k == "asked") asked = int_or0(v)
    else if (k == "recent") recent_push(v)
    else if (k == "past") PT[++NP] = v
    else if (k == "stride") stride = int_or0(v)
    else if (k == "left") left = int_or0(v)
    else if (k == "seen_custom") seen_custom = v
    else if (k == "seen_ai") seen_ai = v
    else if (k == "retitle_raw") retitle_raw = v
    else if (k == "retitle_custom") retitle_custom = v
    else if (k == "retitle_prev") retitle_prev = v
    else if (k == "first") first = v
    else if (k == "job") job_push(v)
    else if (k == "task") { job_push(v); oldtask = 1 }
    else if (k == "task_at") { if (int_or0(v) < retitle_at) oldtask = 0 }
    else if (k == "bag") { if (v ~ /^[a-z0-9 ]+$/) BAG[++NBAG] = v }
    else if (k == "cand") {
        sub(/\t.*/, "", v)   # (before 2026-12-31: words, tab, the prompt)
        if (v ~ /^[a-z0-9 ]+$/ && NC < 3) CW[++NC] = v
    }
}

END {
    fresh = !ok
    if (fresh) {
        turns = 0; strikes = 0; retitle_at = 0; drift_at = 0; since = 0; asked = -1
        seen_custom = ""; seen_ai = ""
        retitle_raw = ""; retitle_custom = ""; retitle_prev = ""
        first = ""
        split("", BAG); NBAG = 0; cands_reset()
        split("", JB); NJ = 0
        split("", RT); NR_ = 0
        split("", PT); NP = 0; stride = 1; left = 0
    }
    while (NBAG > keep) ring_shift()
    # (A state from before `asked`: settled if it was ever judged, or titled
    # by its task: neither label is a guess from the first message.)
    if (asked < 0) asked = (retitle_at || oldtask) ? 2 : 0

    custom = oneline(ENVIRON["DRIFT_CUSTOM"])
    ai = oneline(ENVIRON["DRIFT_AI"])
    spawn = clean(ENVIRON["DRIFT_SPAWN"])
    if (spawn != "") first = cut(spawn, 300)
    if (ai != "") seen_ai = ai
    # The hook looked: no /rename was ever made (an empty DRIFT_CUSTOM alone
    # only says its line is out of the tail).
    if (ENVIRON["DRIFT_NO_RENAME"] == "1") { custom = ""; seen_custom = "" }
    verdict = ""

    if (fresh) {
        ring_reset(words(ENVIRON["DRIFT_TITLE"]))
        seen_custom = custom
    } else if (custom != "" && custom != seen_custom) {
        # The user renamed (/rename): anchor to their own naming from here.
        ring_reset(words(custom))
        strikes = 0; cands_reset()
        seen_custom = custom
        verdict = "renamed "
    }

    p = clean(strip_pasted(ENVIRON["DRIFT_PROMPT"]))
    sub(/^(\302\240| )+/, "", p)
    head = utf8_trim(substr(p, 1, max_chars))

    if (ENVIRON["DRIFT_JOB"] != "") {
        verdict = verdict "job"
        if (job_push(cut(clean(ENVIRON["DRIFT_JOB"]), 200)) && seen_custom == "") {
            retitle()
            verdict = verdict " RETITLE"
        }
    } else if (p == "" || substr(p, 1, 1) == "<" || substr(p, 1, 1) == "/" || index(p, "[message from @") == 1 \
        || index(p, "[pause key]") == 1 \
        || index(p, "[task from @") == 1 || index(p, "[agent-spawn] ") == 1 \
        || index(p, "Another Claude session sent a message:") == 1 \
        || index(p, "Stop hook feedback:") == 1 \
        || index(p, "[Request interrupted by user") == 1 \
        || index(p, "catch me up (sent automatically:") == 1 \
        || index(p, "This session is being continued from a previous conversation") == 1) {
        verdict = verdict "skip tag"
        # A conversation opened by nothing but a paste (Kite and the voice
        # agent send Mack's words that way): that is its first message.
        if (p == "" && first == "" && turns == 0) {
            p = ENVIRON["DRIFT_PROMPT"]
            gsub(/<\/?pasted_content[^>]*>/, " ", p)
            first = cut(clean(p), 300)
        }
    } else {
        W = words(head)
        nw = NW
        if (nw < min_words) {
            verdict = verdict "skip short " nw
            # ("who's pinning cpu?" still says what a tab was opened for.)
            if (first == "" && turns == 0 && nw >= 2) first = cut(p, 300)
        } else {
            turns++
            since++
            # (The first message has its own line.)
            if (NR_ == 6 && RT[1] != cut(first, 160)) past_push(RT[1])
            recent_push(cut(p, 160))
            # (Not in a state from before `first`: this is not its first.)
            if (first == "" && turns == 1) first = cut(p, 300)
            # Bag = union of the ring.
            split("", inbag)
            for (i = 1; i <= NBAG; i++) {
                m = split(BAG[i], bw, / /)
                for (j = 1; j <= m; j++) inbag[bw[j]] = 1
            }
            hit = 0
            m = split(W, ww, / /)
            for (j = 1; j <= m; j++) if (ww[j] in inbag) hit++
            ov = (NBAG > 0) ? hit / nw : 1
            if (ov >= drift_t) {
                ring_push(W)
                strikes = 0; cands_reset()
                verdict = verdict sprintf("on %.2f", ov)
            } else {
                strikes++
                # A pivot phrase is +1 on a prompt that ALREADY drifted; it
                # never fires by itself.
                low = tolower(head)
                for (i = 1; i <= NPIV; i++) if (index(low, PIV[i])) { strikes++; break }
                if (strikes > strikes_needed + 3) strikes = strikes_needed + 3
                cand_push(W)
                verdict = verdict sprintf("drift %.2f strikes=%d", ov, strikes)
                if (strikes >= strikes_needed && turns >= min_turn && now - drift_at >= cooldown) {
                    retitle()
                    drift_at = now
                    split("", BAG); NBAG = 0
                    for (i = 1; i <= NC; i++) ring_push(CW[i])
                    strikes = 0; cands_reset()
                    verdict = verdict " RETITLE"
                }
            }
            # THE REGULAR CHECK: a session can walk away from its label one
            # shared word at a time, or start from a bad one, and never trip
            # the strikes. So every `check_every` substantive prompts the
            # judge sees the latest ones and the label, whatever the overlap.
            # Never over Mack's own /rename: only real drift questions that.
            if (since >= check_every && turns >= min_turn && now - retitle_at >= cooldown && seen_custom == "") {
                retitle()
                verdict = verdict " RETITLE check"
            }
        }
    }

    # THE UPGRADE: a state from before 2026-12-31 whose `task` was the tab's
    # title. A task titles nothing now, so without this the tab would fall
    # back to an older title: the judge gets the label on screen instead.
    # (Under a /rename it titled the tab only if a retitle had replaced that.)
    if (oldtask && verdict !~ /RETITLE/ && \
        (seen_custom == "" || (retitle_raw != "" && retitle_custom == seen_custom))) {
        retitle()
        verdict = verdict " RETITLE"
    }
    # ASKED FOR (the hook's recheck mode): judge the label now. A /rename still in force is never questioned this way.
    # Marked with the time: the same brief asked again is a new question.
    if (ENVIRON["DRIFT_FORCE"] == "1" && !fresh && brief() != "" && \
        (seen_custom == "" || (retitle_raw != "" && retitle_custom == seen_custom))) {
        retitle()
        retitle_raw = retitle_raw " || Judged by hand at " now
        verdict = verdict " RETITLE"
    }

    if (state_out != "") {
        printf "v\t1\nturns\t%d\nstrikes\t%d\nretitle_at\t%d\n", turns, strikes, retitle_at > state_out
        if (drift_at) printf "drift_at\t%d\n", drift_at > state_out
        if (asked) printf "asked\t%d\n", asked > state_out
        if (since) printf "since\t%d\n", since > state_out
        if (seen_custom != "") printf "seen_custom\t%s\n", seen_custom > state_out
        if (seen_ai != "") printf "seen_ai\t%s\n", seen_ai > state_out
        if (retitle_raw != "") printf "retitle_raw\t%s\n", retitle_raw > state_out
        if (retitle_custom != "") printf "retitle_custom\t%s\n", retitle_custom > state_out
        if (retitle_prev != "") printf "retitle_prev\t%s\n", retitle_prev > state_out
        if (first != "") printf "first\t%s\n", first > state_out
        for (i = 1; i <= NJ; i++) printf "job\t%s\n", JB[i] > state_out
        for (i = 1; i <= NBAG; i++) printf "bag\t%s\n", BAG[i] > state_out
        for (i = 1; i <= NP; i++) printf "past\t%s\n", PT[i] > state_out
        if (left) printf "stride\t%d\nleft\t%d\n", stride, left > state_out
        for (i = 1; i <= NR_; i++) printf "recent\t%s\n", RT[i] > state_out
        for (i = 1; i <= NC; i++) printf "cand\t%s\n", CW[i] > state_out
        close(state_out)
    }
    print verdict
}
