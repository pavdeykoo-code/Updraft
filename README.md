# Updraft

**A fast pop-up box for Claude on your Mac.** Press **⌃⇧U** or say **"Hey Updraft"**, ask for something, and get back to what you were doing. No switching apps.

![The Updraft box](docs/updraft.png)

Updraft is a small native app written in Rust, with a Swift helper for speech. It runs on top of [Claude Code](https://claude.com/claude-code), so it uses the Claude account you already have.

> A personal project. Not made or endorsed by Anthropic.

## What it does

- **Sits at the top of your screen.** One dark glass bar that you can drag anywhere. When you look away it becomes a small glowing shape that says what it's doing. Click it to get the bar back.
- **Answers on the screen.** Short answers appear as captions. Long ones open the chat.
- **Shows you where.** Ask "where do I click?" and it can circle the spot, point an arrow at it or leave a note on your screen.
- **Hands-free.** Say "Hey Updraft" to start talking. It answers out loud, and stops the moment you talk over it. Mute yourself with one button.
- **Your kind of voice.** Pick from nine voices and change the pitch, speed, tone and echo.
- **Timers and reminders.** "Remind me in 20 minutes to stretch." It shows up and says it out loud.
- **Ask about anything you see.** Select text in any app and press **⌃⇧S**, or press **⌃⇧E** to ask about the screen.
- **Drop files in.** Drag files onto the box, or paste a picture, and ask about them.
- **Quick commands and sums.** Type `/` for commands like `/fix` and `/explain`, or `12*45` for the answer as you type.
- **Voice typing.** Speech is turned into text on your Mac, not in the cloud.
- **Uses your Mac.** It can look at the screen, click, type and open apps, with a pointer of its own so you can follow along. It waits while you're typing or moving the mouse.
- **Changes course.** Tell it something new while it's working on your Mac and it switches right away. Press **Esc** twice to stop it.
- **Has its own browser** for websites, separate from yours.
- **A team of agents.** Give each one a job, a folder and a memory, and let them work in the background or pass tasks to each other.
- **Light on your plan.** It uses Claude Haiku 5.5 unless you pick a stronger model in Settings.
- **Skills.** Paste a GitHub link to a skill and it installs it.
- **Connections.** Add MCP servers, or let it post to Discord and Slack.

## What you need

- A Mac with Apple silicon and **macOS 26** or later
- [Claude Code](https://claude.com/claude-code), installed and signed in
- [Rust](https://rustup.rs) and Apple's command line tools (`xcode-select --install`)
- Optional: [Voicebox](https://github.com/jamiepine/voicebox) in your Applications folder, for the natural voices. Without it, Updraft talks with the Mac's own voice.

The voice engine stays loaded and can use around 1.5 GB of memory.

## Install

```bash
git clone https://github.com/pavdeykoo-code/Updraft.git
cd Updraft
./build.sh
./install.sh
```

This puts Updraft in the `Applications` folder inside your home folder and opens it. macOS will ask for permissions as you use each feature:

| Permission | What it's for |
| --- | --- |
| Microphone | "Hey Updraft", voice typing and talking |
| Screen Recording | Looking at the screen |
| Accessibility | Clicking and typing |

## Using it

| Do this | To |
| --- | --- |
| Press **⌃⇧U** | Open or hide the box |
| Say **"Hey Updraft"** | Start talking, hands-free |
| Press **⌃⇧M** while talking | Mute or unmute your microphone |
| Press **⌃⇧S** | Ask about the text you selected |
| Press **⌃⇧E** | Ask about the screen |
| Press **↑** in the empty box | Bring back what you asked before |
| Type **/** then **Tab** | Pick a quick command (`/help` lists them) |
| Press **⌘D** in the box | Switch between typing and talking |
| Press **⇧⌘D** in the box | Type with your voice |
| Press **Esc** twice, quickly | Stop what it's doing, from any app |
| Press **⌘,** in the box | Open the settings |
| Click the round white button | Have a spoken conversation |
| Click the name in the box | Switch agents, change the voice, restart or quit |
| Click the menu bar icon | Settings, voice, skills and connections |

In **Settings** you can change the shortcuts that work everywhere, how fast it moves, the colour of the glowing shape, and tell it in your own words how to work for you.

## Good to know

- **It can control your computer.** By default it asks before it acts. There is also a **Just does it** mode that doesn't ask. Only turn that on if you understand the risk, because mistakes happen on your real files and apps.
- **The microphone stays on** while "Hey Updraft" is enabled. Audio is handled on your Mac. You can switch this off in the menu.
- **What you ask goes to Claude**, along with screenshots when it's looking at the screen.
- Skills tell your agents what to do, so only add ones you trust.

## How it's built

| File | Job |
| --- | --- |
| `src/main.rs` | The box, its looks, and the conversation |
| `src/sky.rs` | The glowing shape, captions, drawings and its pointer |
| `src/claude.rs` | Talks to the `claude` command |
| `src/agents.rs`, `src/team.rs` | Agents, memory and background tasks |
| `src/mac.rs` | Seeing the screen, clicking and typing |
| `src/browser.rs` | The built-in browser |
| `src/skills.rs`, `src/connect.rs` | Skills and connections |
| `src/voice.swift` | Listening, its name, and speaking |
| `src/settings.rs`, `src/hotkey.rs` | Settings and shortcuts |
| `src/studio.rs` | The voice panel |

Tests:

```bash
cargo test                        # small parts
test/run.sh /tmp/updraft-shots    # the box, with a stand-in for Claude
test/run.sh team:/tmp/updraft-shots
test/run.sh sky:/tmp/updraft-shots
```

`life/index.html` is a small Game of Life made along the way. Open it in any browser.

## Thanks

- [Voicebox](https://github.com/jamiepine/voicebox) and [Kokoro](https://huggingface.co/hexgrad/Kokoro-82M) for the voices
- [objc2](https://github.com/madsmtm/objc2) for macOS from Rust
