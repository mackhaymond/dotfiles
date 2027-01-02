#!/usr/bin/env bash
# master-shell.sh: what the master agent may run in its shell (docs/master.md,
# "Its shell").
#
# The PreToolUse hook of mcp__pty__run in master/settings.json, the event on
# stdin. A command that plainly only looks runs at once, in every turn: by the
# hook that all his other tabs have for that (~/.claude/hooks/pty-read-only.ts),
# and only if it is `plain` too. Any other needs the same permit as its hands
# (master.sh permit): never a subagent's, nor in a turn that Mack spoke. With that
# it still has to pass auto mode's check, as in every tab. Exit 2 refuses, with
# the reason on stderr.

set -uo pipefail

HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
PATH="$PATH:/opt/homebrew/bin:$HOME/.bun/bin"

# plain (the event on stdin): what the command reads stands in it, letter by
# letter, and is not the key that speaks as Mack (tmux-mcp's user-token) or a
# credential. That hook knows neither. So: nothing by which the shell makes up a
# name; no such name; and only programs that open the files they are given there and
# no others, which is a list of what may, as one of what may not always had a hole
# (awk builds a name, sort reads names from a pipe, grep -r and git diff search a
# folder). (No apostrophe can stand in the perl: it is \x27 there.)
plain() {
  jq -j '.tool_input.command // error' 2>/dev/null | /usr/bin/perl -0777 -e '
    my $command = <STDIN> // exit 1;
    # A line that goes on in the next; and another alphabet, which the disk can take
    # for this one.
    exit 1 if $command =~ /\\\n|[^\x00-\x7f]/;
    # cd OLD NEW makes up a folder, and an empty NEW would not be seen below.
    exit 1 if $command =~ /\bcd\b.*(?<!\S)(?:\x27\x27|"")+(?![^\s|;&<>])/s;

    # Piece by piece, as the shell reads it: an escaped character and a text in single
    # quotes stay as they are, one in double quotes can have a variable or a command in
    # it, and a bare character can also be of a wildcard, a brace, a ( ) or a comment.
    # $flat is the command without its quotes, and what was in them splits nothing.
    my $flat = "";
    while ($command =~ /\G(?:\\(.)|\x27([^\x27]*)\x27|"((?:\\.|[^"\\])*)"|(.))/gs) {
      my ($kept, $quoted, $bare) = ($1 // $2, $3, $4);
      exit 1 if defined $quoted && $quoted =~ /[\$`!]/ or defined $bare && $bare =~ /[*?\[{(\$`#^!"\x27\\]/;
      (my $text = $kept // $quoted // "") =~ tr/\\//d;
      $text =~ s/[\s|;&<>]/_/g;
      $flat .= $bare // $text;
    }
    exit 1 if $flat =~ m{tmux-mcp|cua-cred|user-token|/\.vol/|apns\.json|\.(?:p8|p12|pfx|pem|key)(?!\w)}i;

    my $opens_what_it_names = qr{
        (?:cat|head|tail|wc|ls|stat|file|du|df|ps|pgrep|find|cut|tr|uniq|jq|echo|pwd|date|uptime|basename|dirname|readlink|realpath|which
          |vm_stat|sw_vers|pmset)(?!\S)
      | cd(?:\s+\S+)?$
      | sort(?!\S)(?!.*\s--f)
      | sed\s+-n\s+[\d,;p]+(?!\S)(?!.*\s-)
      | [ef]?grep(?!\S)(?!.*\s-(?:[^-\s]*[rd]|-[dr]))
      | git\s+(?:-C\s+\S+\s+)?(?:log|show|status|branch|rev-parse)(?!\S)
      | tmux\s+(?:list-(?:windows|panes|sessions|clients)|display-message|capture-pane)(?!\S)
          (?!.*\#(?!\{\@?\w+\}))   # a format runs #(a command), and can build that: only plain variables
    }xis;
    $flat =~ s{\d?>&\d|\d?>\s*/dev/null(?!\S)}{}g;
    for my $part (split /[|;&\n]+/, $flat) {
      $part =~ s/^\s+|\s+$//g;
      exit 1 if $part ne "" and $part !~ /^$opens_what_it_names/;
    }'
}

event="$(cat)"
if plain <<<"$event"; then
  # (That hook also lets through what Mack has approved for his tablet, which is no look.)
  allowed="$(/usr/bin/perl -e 'alarm 5; exec @ARGV' bun --no-env-file "$HOME/.claude/hooks/pty-read-only.ts" <<<"$event" 2>/dev/null)"
  [[ "$allowed" == *'"Read-only command '* ]] && { printf '%s\n' "$allowed"; exit 0; }
fi
why="$(bash "$HERE/master.sh" permit <<<"$event" 2>&1)" && exit 0
echo "$why (It was not run: this command does more than plainly look, or reads what is private.)" >&2
exit 2
