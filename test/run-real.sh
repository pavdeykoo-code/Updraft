#!/bin/zsh
cd "${0:a:h}/.."
export UPDRAFT_HOME="$(mktemp -d)"
python3 test/fake-api.py > "$UPDRAFT_HOME/api.log" & A=$!
python3 test/pages.py & W=$!
UPDRAFT_CLAUDE="$PWD/test/real-claude" UPDRAFT_SELFTEST=real target/release/updraft 2>&1 & P=$!
for i in {1..115}; do kill -0 $P 2>/dev/null || break; sleep 1; done
kill $P 2>/dev/null && echo "TIMED OUT"; kill $A $W
sort -u "$UPDRAFT_HOME/api.log"
F="$UPDRAFT_HOME/Updraft/updraft-was-here"
[ -f "$F" ] && echo "PASS the approved command really ran" && rm "$F"
# Claude Code keeps a record of every chat by folder: remove the ones this test made.
R="$HOME/.claude/projects/$(echo "${UPDRAFT_HOME:A}/Updraft" | tr -c 'A-Za-z0-9\n' '-')"
[ -d "$R" ] && rm -rf "$R" "$R-Coder" "$R-Researcher" "$R-Writer"
rm -rf "$UPDRAFT_HOME"
defaults delete updraft 2>/dev/null; true
