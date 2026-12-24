# Get started

Install Tjommie on a computer first. The phone app comes after, because it connects to that computer.

All downloads are on the [latest release page](https://github.com/tsnyders/tjommie/releases/latest).

## Install on Windows

You need Windows 11. You do not need administrator rights.

1. Download `Tjommie-Setup-<version>.exe` and run it.
2. If Windows SmartScreen warns about an unknown publisher, choose **More info**, then **Run anyway**. The installer is not signed yet.
3. Tjommie starts when the install finishes.

## Install on a Mac

You need a Mac with Apple silicon and macOS 15 or later. Install Google Chrome too if you want your agents to have a browser.

1. Download `Tjommie-<version>-arm64.dmg`.
2. Open it and drag **Tjommie** onto **Applications**.
3. Open Tjommie from Applications. macOS blocks it the first time.
4. Open **System Settings**, then **Privacy & Security**, scroll down and choose **Open Anyway**.
5. If macOS asks about your local network or your keychain, allow it.

Your Mac runs its own agents. To also control the agents on a Windows PC, see [The phone app](phone.md#pair-a-device) for the pairing steps, which are the same for a Mac.

## Install on Android

1. Download `Tjommie-Android-<version>.apk` and open it on your phone.
2. Allow the install if Android asks.
3. Pair it with your computer. See [The phone app](phone.md).

## Set up a provider

You need at least one [account](accounts.md) before an agent can work. For Claude or Codex:

1. Install Claude Code from [claude.com/claude-code](https://claude.com/claude-code), or install Codex with `npm install -g @openai/codex`.
2. On the first screen of Tjommie, choose **Sign in to Claude** or **Sign in to Codex**.
3. Finish the sign-in in your web browser. Tjommie notices when you are done.

For OpenCode, Antigravity and OpenRouter, add an account in **Settings**, then **Accounts**.

On Windows, the Codex card offers **Set up Codex's sandbox**. Codex agents that work in their own folder need it. Windows asks for administrator permission once.

## Make your first agent

1. Choose **Create your first agent**, or **New agent** in the sidebar.
2. Fill in **Name** (up to 40 characters) and **What should this agent do?**
3. Pick a **Color** and a **Shape**.
4. Under **Account and model**, choose the **Provider**, **Account** and **Model**.
5. Choose **Its own folder** or **A project folder**.
6. Choose its **Autonomy**. If you are not sure, choose **Always ask**. Antigravity agents can only use **Full auto**. See [Chat and approvals](chat-and-approvals.md#how-much-an-agent-may-do).
7. Turn on **Browser** if the agent needs the web.
8. Choose **Create agent**.

## Send your first message

Open the agent, type what you want and press **Enter**. **Shift+Enter** starts a new line.

The agent starts to work. If it needs your permission, a card appears in the chat.

## Bring agents from another computer's setup

The first screen offers **Import from a folder**. Later, use **Import agents** under **Settings**, then **Agents**. Imported agents start at **Always ask**, their routines are paused, and no sign-ins come with them. Set imported Antigravity agents to **Full auto** before you use them.
