# Tjommie

Tjommie is a free, open-source Windows 11 app for AI agents that chat with you, work on your PC, talk to each other and run routines.
The agents run on your own computer through the official command-line tools of Claude Code, Codex, OpenCode and Antigravity, with your own accounts. OpenRouter models work too.

![Agents overview in dark mode](docs/screens/agents-dark.png)

**[Download Tjommie](https://github.com/tsnyders/tjommie/releases/latest)**: a Windows installer, a Mac app and an Android app.

The [user guide](docs/guide/README.md) explains every feature in plain language.

## How it works

### 1. Install

Download `Tjommie-Setup-<version>.exe` and run it. Tjommie needs Windows 11. It installs for your Windows user only, needs no administrator rights, and starts Tjommie when it finishes.
Windows SmartScreen may warn about an unknown publisher, because the installer isn't signed yet: choose **More info**, then **Run anyway**.
Your agents, chats and settings are kept in `%LOCALAPPDATA%\Tjommie`. Uninstalling leaves them there.

#### On a Mac

Tjommie runs your agents on the Mac itself, listed as **This Mac** in the sidebar, and can also drive the agents on your Windows PC. You need a Mac with Apple silicon and macOS 15 or later. Agents browse with their own copy of Google Chrome Beta, which Tjommie downloads from Google the first time one needs it (about 300 MB).

1. Download `Tjommie-<version>-arm64.dmg` from the [latest release](https://github.com/tsnyders/tjommie/releases/latest).
2. Open the disk image and drag **Tjommie** onto **Applications**.
3. Open Tjommie from Applications. macOS blocks it the first time, because the app isn't signed with an Apple Developer ID.
4. Open **System Settings**, then **Privacy & Security**, scroll down, and choose **Open Anyway** next to the message about Tjommie. macOS then asks for your password, and may ask whether to open it: choose **Open Anyway**.
5. To use the agents on a Windows PC as well, open Tjommie on the PC, then **Settings**, then **Devices**, then **Pair a device**, and choose **Show pairing code**, then **Copy code**. Windows and macOS don't share a clipboard, so get the code to the Mac yourself, and paste it into **Pair with your PC**. Keep **Pair a device** open on the PC until the Mac says it has paired: closing it cancels the code. A code works once and lasts ten minutes, and the PC has to be awake with Tjommie open.

If macOS asks whether Tjommie may find devices on your local network, allow it, so it can reach your PC.
Tjommie updates itself when it runs from the Applications folder: choose **Restart** when it offers a new version, or it updates the next time you quit. Version 0.8.2 and older can't, so replace those by hand from the disk image and repeat step 4. If macOS asks to let Tjommie use your keychain, choose **Always Allow**.
Its settings and the PCs it has paired with are kept in `~/Library/Application Support/Tjommie`, and the keys for those PCs in your keychain.

### 2. Sign in

Tjommie runs your agents with Claude Code and Codex, so install at least one of them first: Claude Code from [claude.com/claude-code](https://claude.com/claude-code), or Codex with `npm install -g @openai/codex`. For OpenCode, Antigravity and OpenRouter, add an account in Settings, then Accounts. The [user guide](docs/guide/README.md) explains each one.
The first screen has a card for each, and says what is missing. Once a tool is installed, click **Sign in to Claude** or **Sign in to Codex**. Your browser opens the provider's sign-in page, and Tjommie notices when you are done.
Tjommie keeps its own sign-in, separate from how you use these tools yourself, and never sees your password.
Codex agents that work in their own folder need Codex's sandbox. The Codex card offers **Set up Codex's sandbox**, and Windows asks for administrator permission once.

| Before the tools are installed | Signed in |
|---|---|
| ![Set up Tjommie, tools not installed](docs/screens/setup-not-installed-dark.png) | ![Set up Tjommie, signed in](docs/screens/setup-signed-in-dark.png) |

### 3. Create your first agent

Click **Create your first agent**, or **New agent** in the sidebar. Give the agent a name, a colour and a shape, and say what it should do.
Then choose its account and model, its folder, how much it may do without asking (see Autonomy levels below), and whether it gets a browser.

| New agent | Your agents |
|---|---|
| ![New agent form](docs/screens/new-agent-dark.png) | ![Agents screen with four agents](docs/screens/agents-dark.png) |

### 4. Chat and approvals

Open an agent and type. **Enter** sends and **Shift+Enter** starts a new line. The row under the box attaches files, mentions another agent, shows the agent's model (a menu changes it), dictates and sends.
If the agent is busy, your message steers it or waits in a queue. With the box empty, the round button stops the turn.

When an agent wants to do something it isn't allowed to do on its own, an approval card appears in the chat. It shows what the agent wants and the exact command.
**Approve** allows it once, **Deny** refuses, and **Always allow** saves a rule for that agent when the request names one.

Files an agent shares show up as cards. Click one to preview an image, a Markdown file, a PDF, or audio or video. **Download** saves it where you choose.

| A conversation | An approval |
|---|---|
| ![A chat with an agent](docs/screens/chat-dark.png) | ![An approval card](docs/screens/approval-dark.png) |

### 5. Team rooms and exchanges

The **Everyone** room holds every agent. **New room** makes a room with the agents you pick. Mention an agent by name in a room to hand it work.
An **exchange** is one agent asking another. Open it to see who asked whom and read the whole thing. Its box replies in Everyone with both agents mentioned.
Settings, then Agents, sets how many requests agents may pass between each other in one chain.

| Everyone | An exchange |
|---|---|
| ![The Everyone room](docs/screens/room-dark.png) | ![An exchange between two agents](docs/screens/exchange-dark.png) |

### 6. Projects

A project is a team of agents working on one Git repository. **Projects** in the sidebar lists your teams. **New project** asks for a name, a repository you choose on this PC, a base branch and the branch to integrate into, and the agents on the team, each with one or more roles: Lead, Developer, Reviewer or Tester. An agent can be on only one active project.
Add tasks to a team. A task has instructions and a developer, and can have a reviewer and a tester. Saving a team or a task starts no work: **Start task** does. Each task works in its own isolated worktree.
**Run review** and **Run checks** look at the task's committed changes, and **Integrate accepted commit** brings the exact commit that passed into your target branch on this PC. **Open team room** opens the team's room.

| Projects | A task |
|---|---|
| ![Projects screen with a team and its tasks](docs/screens/projects-dark.png) | ![A task's detail](docs/screens/project-task-dark.png) |

### 7. Routines

A routine is a prompt an agent runs on a schedule. **Routines** in the sidebar lists every agent's routines, and **Add routine** makes a new one.
A routine has a name, what to do, the days and times, the time zone those times are read in, and a **Stop after** limit. The editor lists the routine's recent runs.
If a routine fails, Tjommie shows a notification.

| Routines | The routine editor |
|---|---|
| ![Routines screen](docs/screens/routines-dark.png) | ![Routine editor](docs/screens/routine-editor-dark.png) |

### 8. The agent's browser and Logins

Turn on **Browser** in an agent's settings. Then open the panel beside its chat with the panel button, **Ctrl+B**, or **Open browser** in the chat's More menu. In a window too narrow for both, the panel opens over the chat instead; **Escape** closes it.
The browser is built into Tjommie and uses Microsoft Edge WebView2. You and the agent share the same tabs, and each agent keeps its own browser profile.
Click **Take control** before you type or click, and **Return to agent** to hand the page back. Google may block sign-in in automated browsers, and Tjommie says so in the panel. On a Mac, **Sign in with Chrome** there opens a normal Chrome window to sign in with.

The key button beside the address opens the logins menu: **Fill a saved login**, **Saved logins** and **Manage logins**.
Settings, then Logins, lists the logins saved on the PC that runs your agents. A new login is typed into a separate Logins window, and its username and password never appear in the main window or in a chat.
Before it fills anything, Tjommie confirms the exact HTTPS site.

| The browser panel | The logins menu |
|---|---|
| ![Browser panel open over a chat](docs/screens/browser-dark.png) | ![Logins menu over a page](docs/screens/logins-menu-dark.png) |

### 9. Pair the Android companion

Install the Android app from the same release page. On the PC, open Settings, then Devices, then **Pair a device**, and scan the code in the Android app or paste it there.
A code works once and lasts ten minutes. Pairing works on the same Wi-Fi as the PC, or over mobile data when the relay is on. The PC has to be awake.
Every paired device has full owner authority. Revoke a lost phone from the same Devices screen.
See [`packages/mobile/README.md`](packages/mobile/README.md) for signing and build details.

| Devices | Pair a device |
|---|---|
| ![Devices settings](docs/screens/devices-dark.png) | ![Pair a device dialog](docs/screens/pair-dialog-dark.png) |

## Features

| Accounts | Usage | Light theme |
|---|---|---|
| ![Accounts settings](docs/screens/accounts-dark.png) | ![Usage settings](docs/screens/usage-dark.png) | ![Agents screen in light mode](docs/screens/agents-light.png) |

- **Accounts and usage**: Settings, then Accounts, holds your Claude Code, Codex, OpenCode, Antigravity and OpenRouter accounts, each a subscription or an API key (OpenRouter: a key only). Settings, then Usage, shows tokens and cost for today, this week, this month and this year, by agent, account or model.
- **Spending caps**: An API-key account has a spending cap in dollars. Agents stop using the key once its total spend reaches the cap. The figure is an estimate from the prices Tjommie knows, not an invoice, so your provider's bill may be higher.
- **Autonomy levels**: Each agent is set to **Always ask**, **Own folder** or **Full auto**. Always ask checks with you before every change. Own folder lets the agent work freely in its own folder and asks before anything else. Full auto never asks, and Tjommie asks you to confirm before it turns it on.
- **Dictation**: Use the dictate button in a message box and speak. The words land in the box for you to edit, and dictation never sends. Speech recognition runs on this PC, in English, with a model you download in Settings, then Voice. It listens on the Windows default microphone, and Windows has to let desktop apps use the microphone (in Windows Settings, then Privacy & security, then Microphone).
- **Files**: Files an agent shares appear as cards in the chat, with a preview and a **Download** that asks where to save. Settings, then Files, shows the size limits.
- **The tray**: Closing the window keeps Tjommie running in the Windows tray. Left-click the icon to show the window. Right-click for **Open Tjommie**, **Restart to update** (when an update is ready) and **Quit Tjommie**.
- **Notifications**: Tjommie shows a Windows notification when an agent needs approval, finishes, fails or hits a usage limit, and when a routine fails. It stays quiet while its window is in front. Clicking a notification opens that chat or room.
- **Start at sign-in**: Tjommie starts hidden in the tray when you sign in to Windows. Turn it off in Settings, then General.
- **Automatic updates**: Tjommie checks GitHub Releases a minute after it starts and then every six hours. It downloads an update in the background and installs it when you quit. It checks each download against the checksum in the release before it runs it. **Check now** and **Restart** in Settings, then General, do it on demand.
- **Keyboard-only use**: Tab and Shift+Tab move between controls, the arrow keys move inside lists and groups of choices, and Enter or Space presses a button.
- **Light and dark**: Tjommie opens in dark. Settings, then Appearance, offers Dark, Light or System, larger text, and compact spacing.

## Use

- Closing the window keeps Tjommie in the tray, so agents and routines keep working. To stop Tjommie, choose **Quit Tjommie** in the tray menu.
- **Ctrl+B** opens or closes the browser panel. **Escape** closes it, unless a dialog or menu is open: then Escape closes that first.
- **Ctrl+=** and **Ctrl++** zoom in, **Ctrl+-** zooms out, and **Ctrl+0** goes back to 100%. These work while a page in the agent's browser has the keyboard.
- **Enter** sends a message and **Shift+Enter** starts a new line. **Ctrl+Enter** approves in a focused approval card.
- In the mention list, **Up** and **Down** move, **Tab** or **Enter** picks, and **Escape** closes the list.

## Build

See [`docs/DEVELOPMENT.md`](docs/DEVELOPMENT.md) for building, running from source and the tests.

## License

[Apache-2.0](LICENSE). Tjommie is an independent project, not affiliated with the makers of Grok Bot, Claude Code, Codex, OpenCode, Antigravity or OpenRouter.
