#!/bin/zsh
# Real clicks and typing from the built app, with the permissions the user gave Updraft, into another app's window.
cd "${0:a:h}/.."
T=target/release/updraft-target
if [ ! -e $T ] || [ test/target.swift -nt $T ]; then swiftc -O test/target.swift -o $T || exit 1; fi
D="$(mktemp -d)"
# It uses the mouse and keyboard for about two seconds, so only when nobody has touched the Mac for a while.
idle() { ioreg -c IOHIDSystem -d 4 | sed -n 's/.*"HIDIdleTime" = \([0-9]*\).*/\1/p' | head -1; }
for i in {1..${UPDRAFT_PATIENCE:-45}}; do [ $(idle) -gt 45000000000 ] && break; sleep 1; done
[ $(idle) -gt 45000000000 ] || { echo "SKIPPED: someone is using the Mac"; exit; }
$T > $D/got & P=$!
for i in {1..40}; do grep -q spot $D/got && break; sleep 0.1; done
touch $D/said
open -n -W --env "UPDRAFT_SELFTEST=clicks:$(sed -n 's/^spot //p' $D/got)" --stdout $D/said "$PWD/Updraft.app"
kill $P
cat $D/said; echo "--- the other app:"; tr '\n' ' ' < $D/got; echo
[ $(grep -c 'got a click' $D/got) = 2 ] && [ "$(sed -n 's/^got \(.\)$/\1/p' $D/got | tr -d '\n')" = "herecopy" ] && echo "PASS clicks and typing arrive, from the running app and from a fresh copy" || echo "FAIL clicks and typing"
