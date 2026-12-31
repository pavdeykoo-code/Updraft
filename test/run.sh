#!/bin/zsh
# Self-test with the stand-in claude. Usage: test/run.sh <screenshot folder> | team:<folder> | sky:<folder> | keys: | live:<question|question>
# They stay out of the way: windows go under yours, and the keyboard stays with you. Each uses its own copy of the app, so
# the box, team and sky tests can run side by side. Only keys: takes the real keyboard, for two seconds, once nobody has touched
# the Mac for a while (and UPDRAFT_MENUS=1 opens real menus). live: asks the real Claude; live:aloud:<question> also talks, muted.
cd "${0:a:h}/.."
idle() { ioreg -c IOHIDSystem -d 4 | sed -n 's/.*"HIDIdleTime" = \([0-9]*\).*/\1/p' | head -1; }
N=updraft-box
case "$1" in
  team:*|live:*) N=updraft-team;;
  sky:*) N=updraft-sky;;
  keys:*) for i in {1..${UPDRAFT_PATIENCE:-45}}; do [ $(idle) -gt 45000000000 ] && break; sleep 1; done
    [ $(idle) -gt 45000000000 ] || { echo "SKIPPED: someone is using the Mac"; exit; };;
esac
export UPDRAFT_HOME="$(mktemp -d)"
[ $N = updraft-team ] && { python3 test/pages.py & W=$!; }
mkdir "$UPDRAFT_HOME/bin"
cp target/release/updraft "$UPDRAFT_HOME/bin/$N"
cp -R target/release/updraft-ears voice "$UPDRAFT_HOME/bin/"
export UPDRAFT_MUTE=1
# A stand-in for GitHub, with one skill in it.
G="$UPDRAFT_HOME/web/me/kit/tar.gz"; mkdir -p "$G" "$UPDRAFT_HOME/kit-1"
printf -- '---\nname: door-maker\ndescription: Makes doors\n---\nDoors are red.\n' > "$UPDRAFT_HOME/kit-1/SKILL.md"
tar -czf "$G/HEAD" -C "$UPDRAFT_HOME" kit-1
[[ $1 == live:* ]] || export UPDRAFT_GITHUB="file://$UPDRAFT_HOME/web"
[[ $1 == live:* ]] || export UPDRAFT_CLAUDE="$PWD/test/fake-claude"
UPDRAFT_SELFTEST="$1" RUST_BACKTRACE=1 "$UPDRAFT_HOME/bin/$N" 2>&1 & P=$!
for i in {1..115}; do kill -0 $P 2>/dev/null || break; sleep 1; done
kill $P 2>/dev/null && echo "TIMED OUT"
[ -n "$W" ] && kill $W
# Claude Code keeps a record of every chat by folder: remove the ones this test made.
R="$HOME/.claude/projects/$(echo "${UPDRAFT_HOME:A}/Updraft" | tr -c 'A-Za-z0-9\n' '-')"
[ -d "$R" ] && rm -rf "$R" "$R-Researcher" "$R-Writer"
rm -rf "$UPDRAFT_HOME" ~/Library/WebKit/$N ~/Library/Caches/$N
defaults delete $N 2>/dev/null; true
