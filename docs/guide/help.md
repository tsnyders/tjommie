# Help, updates and privacy

## Update Tjommie

Tjommie checks for updates shortly after it starts and then every six hours. It downloads them in the background and installs them when you quit.

1. To check now, open **Settings**, then **General**, and choose **Check now**.
2. When an update is ready, choose **Restart**.

On a Mac this works when Tjommie runs from the Applications folder. Version 0.8.2 and older must be replaced by hand. Update the phone app from the release page.

## Keep it running

Closing the window keeps Tjommie running, so agents and routines carry on. On Windows it stays in the tray: right-click the icon for **Open Tjommie** or **Quit Tjommie**. On a Mac, **⌘Q** quits, and **Settings**, then **General**, sets what closing the window does. You can also turn off starting at sign-in there.

## Common problems

| Problem | What to do |
|---|---|
| "Not signed in" | Sign in for that provider, then choose **Check again**. See [Accounts](accounts.md) |
| "The provider refused the sign-in or key" | Sign in again, or use **Replace key** |
| "There is no credit left at the provider" | Add credit at the provider. OpenRouter can also refuse a request when your balance is very low |
| "The provider is limiting requests" | Wait and choose **Retry** |
| "The conversation is too long for this model" | Start a new one or pick a larger model |
| A program is "not installed" | Install it from the link shown |
| The phone cannot connect | Check the computer is awake, then the **Relay** in **Devices** |
| A routine did not run | The computer was off, or Tjommie was closed |
| The computer goes to sleep while an agent works | Turn on **Keep this computer awake while agents work** in **Settings**, then **General**. Closing a laptop still puts it to sleep |

## Get a report

In **Settings**, then **Diagnostics**, choose **Refresh checks**, then **Copy report** or **Save report**. The report holds versions and health results. It has no names, paths, keys or messages. Report bugs on [GitHub](https://github.com/tsnyders/tjommie/issues). Issues there are public.

## Where your data is kept

- Windows: `%LOCALAPPDATA%\Tjommie`. Uninstalling leaves it there.
- Mac: `~/Library/Application Support/Tjommie`, and keys in your keychain.

**Settings**, then **Files**, has **Clear temporary data**.

## Privacy

- Your agents, chats and settings stay on your computer. We found no usage tracking in the app's code.
- What you send to an agent goes to its provider, under that provider's rules.
- An agent with a browser visits websites as any browser does.
- Phone notifications and the relay pass through outside services. You can turn the relay off, or set your own, in **Devices**.
- Tjommie checks GitHub for updates.

## Keys

| Key | What it does |
|---|---|
| **Ctrl+B** | Open or close the browser panel (Windows) |
| **Escape** | Close a menu, dialog or panel |
| **Ctrl+=**, **Ctrl+-**, **Ctrl+0** | Zoom in, out, reset (Windows) |

**Settings**, then **Appearance**, offers **Dark**, **Light** or **System**, larger text and compact spacing.

Tjommie is an independent project. It is not affiliated with the makers of Claude Code, Codex or the other providers. Licensed under [Apache 2.0](../../LICENSE).
