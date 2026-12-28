# Chat and approvals

Each agent has its own chat. You type what you want, and it works. When it wants to do something it may not do alone, it asks.

## Send messages and files

1. Type in the box and press **Enter**. **Shift+Enter** starts a new line.
2. To add files, choose **Attach files**. One message takes up to 20 files. A file may be up to 200 MB, and one message up to 200 MB in total.
3. Type `@` to mention another agent.

If the agent is busy, your message steers it or waits in a queue. With Antigravity, it waits. With the box empty, the round button stops the agent.

The model name under the box opens a menu where you can change the model. A change of model starts a new session.

## Dictation

On Windows and Android, choose **Start dictation**, speak, then **Stop dictating**. The words land in the box for you to check. Dictation never sends by itself.

On Windows it works in English, on your PC, after you choose **Download English model** in **Settings**, then **Voice**. It uses the default microphone. Dictation is not available on a Mac.

## Files from an agent

Files an agent shares appear as cards. You can preview images, Markdown, PDF, audio and video. **Download** saves a copy where you choose. Animated GIF and WebP images and password protected PDFs are not previewed.

If your computer cannot play a video or sound, the preview says so. Choose **Download** and open it in another app.

## Watch an agent work

While an agent works, one line in the chat says what it is doing now. When it is done, the line says how many steps it took and how many failed. Choose the line to see every step, and again to close it.

## Answer a question

When an agent needs your choice, it can show a question with two to six answers. Choose one, or choose **Something else** and type your own. On a computer, the keys **1** to **6** also choose an answer when the cursor is not in a text box and only one question is open.

In a room, an answer you type must mention the agent that asked, such as `@Name`. Choosing an answer does that for you.

The agent stops and waits for your answer. This is not an approval: an answer never lets an agent do more than its **Autonomy** allows.

## Answer an approval

The card shows what the agent wants to do, often with the exact command. Read it, then choose:

- **Approve**: allow it this once.
- **Deny**: refuse.
- **Always allow**: save a rule for this agent, when the card offers it. The card says what it saves. With OpenCode and OpenRouter, this exists for commands and tools, not for file edits.

On Windows, **Ctrl+Enter** approves a card that has the focus. On a Mac, **⌘↩** approves and **⌘⌫** denies.

## How much an agent may do

You set **Autonomy** when you make an agent, and can change it in **Agent settings**.

- **Always ask**: asks before every change it makes.
- **Own folder**: works freely inside its own folder and asks before anything else. Claude agents also ask before most shell commands.
- **Full auto**: never asks. It can run any command and change any file your Windows or Mac account can. Tjommie asks you to confirm with **Use Full auto**.

## OpenCode's "execute" step

An OpenCode or OpenRouter agent may show a step called **execute** that did not ask you. It runs a small calculation that cannot reach your files or run commands. If it wants to open a web address or use a connected tool, it asks first, unless the agent is on **Full auto**.

Tjommie switches off OpenCode's own timed jobs, helper agents and worktrees in every mode, because OpenCode starts them without asking. Use [routines](routines.md) for timed work.

## Antigravity runs on Full auto only

In this version, an Antigravity agent can only run on **Full auto**. The app says: "Antigravity can only run on Full auto: it does not always ask before running commands." The other two choices are shown but cannot be picked. Tjommie never switches an agent to Full auto by itself. You choose it.

The reason: a project folder can contain Antigravity settings that run commands without asking. So Tjommie cannot promise that it asks first.

- Use Antigravity only in folders you trust.
- If you want **Always ask** or **Own folder**, choose Claude, Codex, OpenCode or OpenRouter.

## Limits

- Own folder is not a locked box. The agent can still read the rest of your user or home folder. Codex agents can read each other's folders.
- In Own folder, an agent can still write through a link (symlink) that already exists in its folder and points outside it.
- OpenCode and OpenRouter agents ignore a project's own OpenCode settings and plugins, because those could run code without asking. They do read the project's `AGENTS.md`. They cannot start sub-agents.

## Pause or delete an agent

Choose **Pause agent** to stop it working until you choose **Resume agent**. **Delete agent** removes its chat, routines and home folder, including notes, inbox and browser profile. Attached project folders are not touched.

Each agent has a home folder (**Open home folder**) and a notes file (**Open notes.md**).
