#!/bin/zsh
# Puts the built Updraft.app in ~/Applications and restarts it. Chats, agents and permissions stay.
# install.sh quiet: starts it hidden, without taking the keyboard. install.sh voice: with the voice panel open.
cd "${0:a:h}"
A="$HOME/Applications/Updraft.app"
codesign --verify --deep --strict Updraft.app || exit 1
P=($(pgrep -f "^$A/Contents/MacOS/Updraft"))
[ -n "$P" ] && kill $P && for i in {1..50}; do kill -0 $P 2>/dev/null || break; sleep 0.1; done
mkdir -p "$HOME/Applications"
rm -rf "$A" && cp -R Updraft.app "$HOME/Applications/" && codesign --verify --deep --strict "$A" && { if [ -n "$1" ]; then if [ "$1" = voice ]; then open "$A" --args --voice; else open -g "$A" --args --quiet; fi; else open "$A"; fi } || exit 1
sleep 2
echo "Updraft $(defaults read "$A/Contents/Info" CFBundleShortVersionString) is running: $(pgrep -f "^$A/Contents/MacOS/Updraft" | tr '\n' ' ')"
