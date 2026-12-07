# Changelog

## Unreleased

- Live, in the sidebar, shows every agent at work and in line: what it works on and in which repository, how far along its to-do list it is (or how many tools it has used), how long it has run, its tokens and memory, and how much of its account's limit is left. It updates as they work; a row opens the agent's chat.
- Projects can watch a Linear team's open tickets (optionally only some Linear projects or labels). Every agent in the project sees them in its brief and can read any of them in full, read only, without its own Linear link.
- Settings, Accounts has a Linear section: add a Linear account with a personal API key (Tjommie checks it with Linear first and keeps it in this computer's credential store), and remove it.
- A project's page has a Linear card: connect a Linear account and team, optionally narrow it to some Linear projects or labels, change or disconnect it, and see how many open tickets it watches and when they were last read.
- Agents take turns: at most 3 work at once (change it in Settings, Agents), and the rest wait in line, so an @everyone in a big team no longer starts every agent together. When many agents have been used, the one idle longest is unloaded first.
- An agent waiting for its turn says so, with its place in line, on its card and in its chat. An @everyone that would wake more than 10 agents asks before sending.
- Agents have a description, shown on their card, and a thinking level (Default up to Max) in their settings. Claude Code and Antigravity take Low to Max, Codex Low to Extra high, and OpenCode has none.
- Import all, on the Agents tab, copies every Paseo agent onto its matching account (Kuumba and ShelfTech to the Claude accounts named for them) with its rules, model, thinking level, mode and a description, after showing what it will do per account. Importing again updates those agents instead of copying them, including ones imported before from an account card. Paseo itself isn't changed.
- Remove duplicates, on the Agents tab, finds agents with the same account, model and instructions, keeps the oldest of each and removes the ones you leave ticked, with their chats.
- Antigravity and OpenCode agents: Settings, Accounts has a section for each, and their models can be picked in a chat, New agent and an agent's form. Each uses the sign-in of its own command (agy or opencode) on this computer, so there is one account for each. When the command is missing, its section says how to install it; restart Tjommie afterwards to add its account. OpenCode agents ask before editing files or running commands unless they have Full autonomy.
- Each account card in Settings, Accounts lists the agents that use it, naming the first few and counting the rest. Import agents… copies agents from another account onto this one, with their name, look and instructions; a model the account doesn't have becomes its default, and a name already in use gets the account's name after it. The originals stay where they are.
- Import from Paseo…, on an account card, lists the Paseo agent profiles on this computer for that account's provider, grouped by their part in the flow (leads, workers, specialists, security, review) and filterable by family (Kuumba, ShelfTech, General); an account named for Kuumba or ShelfTech opens on that family's agents. Tick the ones you want, or Select all in a group, and they become agents on that account, with the profile's notes as their instructions.
- Add more…, at the end of a project's agent list in the model picker, makes an agent yourself or describes it to the AI: say what it should do and give your rules, see the project context it will read, and the lead drafts the agent with rules of its own for you to review and save.
- The model button in a chat now goes step by step: pick a provider, then one of its models, then (in a project) the agent that gets it, with Add more… at the end. Picking another agent opens its chat, and its first answer there reads the conversation you came from; the chat says "Catching up on the conversation…" until it answers.
- Ask the lead, in a project's Project view, starts a message asking the lead to draft an agent. The lead's draft shows as a card in its chat and in the Project view: Review and save opens it in New agent to change and save, and Discard drops it. The lead never makes an agent on its own from a draft.
- New agent in a project's Project view makes an agent with its name, role, model, account, description and instructions, and adds it to the team. If adding it to the team fails, the agent is kept and Save tries only that again.
- An agent in a project has a Project view in its chat's side panel: the project's repositories, open tasks and accounts, how full the agent's memory is (with a warning when it is nearly full), and the team with each agent's role, model, account and description.
- Chat about this project, on a project's page, opens its lead's chat. Before each message you send, every agent in a project gets a short brief on it: its repositories, team, open tasks and accounts. A team without a lead asks which agent to chat with.
- Every Claude model can now be picked, including Fable 5.2, Opus 5.5, Sonnet 5.5 and Haiku 5.5, along with the models Codex keeps under More models. Other model… in a chat's model menu takes any model by its name.
- A chat's message box has an account button beside the model: it shows the account the agent is using, and opens that provider's accounts to move the agent to another (accounts a project leaves out are shown but can't be chosen) or to add a subscription or API key. After a move the agent catches up on the conversation before it answers.
- Code in agent replies and Markdown files has a copy button: press it to copy the command or text exactly.
- Projects can now hold several repositories, each with its own branch, and each task works in one of them.
- A project can be limited to chosen subscription accounts, and its agents moved to another of them in one step, from the Setup card on the project's page.
- New projects are set up in four steps (repositories, subscriptions, a lead agent, start) and can't start work without their lead.
- A new team can take its repository from GitHub: sign in to one or more GitHub accounts, search an account's repositories and clone one into Tjommie Projects in your home folder. The team's form can also make a new Claude or Codex agent that joins it. Tjommie uses the GitHub login only to list and clone, and doesn't give it to your agents.
- On a Mac, Tjommie now runs your agents itself, with no Windows PC needed: Claude Code and Codex agents work on the Mac, listed as This Mac, and a paired PC is still there to switch to. Agents' browsers, dictation, saved website logins and automated project reviews still need a PC.
- On a Mac, Tjommie asks for Touch ID or your Mac's password when it opens, and again after your Mac or its screen sleeps. Your agents keep working while it's locked.
- CoWork lets you and a friend share what your agents are working on through your shared Git repository, so agents avoid editing the same files. Turn it on from a team's page under Projects, on your PC or on a Mac paired with it.
- On a Mac, Settings now opens while your PC is off. Logins, Agents, Accounts, Usage and Devices belong to the PC, so each says why it can't be reached and offers Try again.
- On a Mac, the Kiln theme has new glass controls. The chat header's buttons sit together in one glass capsule, round buttons such as Back are glass, choices such as Light, Dark and System sit on a glass track with a light pill on the one chosen, and New agent on the Agents screen is a round dark + button. Aegis looks as it did.
- On a Mac in Kiln, the Agents screen's search is always there: a glass bar across the page under the title.
- On a Mac in Kiln, a round button appears at the bottom right of a chat when you scroll up; press it to go back to the newest message. The top of the chat fades out under the header.
- On a Mac in Kiln, text fields use Kiln's own colours for the placeholder, the caret and the selection, in light and dark.
- In dark mode, the caret in a text field is now light, so you can see where you are typing, and the placeholder text is easier to read. This covers every text field, such as a name, a pairing code and a room's message box. A chat's message box was already right.
- On a Mac in Kiln, the message box is one row: a round glass + for files, a glass field with @ and the model inside it, and one round dark button. That button sends once you have typed something, and with nothing typed it stops a working agent. Dictation is not on a Mac yet, so the button has no microphone there: with nothing to send or stop it is dimmed. Hints and status lines sit above the row. In a narrow window @ and the model move under your text, and in the narrowest window with Larger text and zoom the two round buttons move under the field. Aegis keeps its message box.
- On a Mac, the microphone in Aegis's message box now says dictation isn't available on this Mac. It said this PC.
- On a Mac, Pair & Connect on the Pair with your PC screen is no longer cut off in a narrow window with larger text or zoom. The form takes more of the window's width there, and at the largest sizes the button's words take two lines. While Tjommie waits for Keychain permission, that note now wraps instead of running under the buttons.
- On a Mac, in a narrow window with larger text or zoom, a room's members panel shows Agents settings as its gear alone, so there is still room in its top bar to drag the window.
- On a Mac, the menu bar shows Tjommie's own mark, its three agents, instead of a speech bubble. It follows a light or dark menu bar.
- On a Mac paired with a PC, Settings, Logins says that unlocking, adding, editing or deleting a login opens a window on that PC's screen, and says what to check on the PC when the window fails or isn't answered.
- On a Mac paired with a PC, Settings, Accounts says that sign-in and Codex's sandbox prompt open on that PC, that API keys stay in Windows Credential Manager there and that Claude Code and Codex are installed there, and no longer offers Open the page again, because that page can only finish on the PC.
- On a Mac paired with a PC, first-run setup says that Claude Code, Codex, their sign-in pages and the sandbox prompt are on that PC.
- On a Mac paired with a PC, Settings, General lists every section that belongs to the PC, including Logins, and Settings, Files no longer mentions Windows or Android save dialogs.
- Diagnostics now shows file transfers as available.
- On a Mac, saving a shared file starts in your Downloads folder, and the card's messages while saving no longer mention Windows.
- On a Mac, clicking Tjommie in the Dock while a full-screen window you just closed is still leaving full screen now keeps the window, instead of letting it hide a moment later.
- Cancelling a sign-in during setup now lets you sign in again straight away.
- First-run setup no longer offers to open a waiting sign-in again, which was always refused: cancel, then sign in again.
- On a Windows PC paired with another PC, Settings, Accounts no longer offers Open the page again, because that page can only finish on the host PC.
- If Tjommie on your PC can't close a sign-in you cancel, the account no longer stays stuck waiting on it until Tjommie restarts: once that sign-in ends, you can sign in again.
- On a Windows PC paired with another PC, first-run setup now says that sign-in pages and Codex's sandbox prompt open on the host PC.
- Signing in to or removing a Claude account in Tjommie on your PC now keeps to that account's own folder, so it can't sign Claude Code itself out.
- On a Mac paired with your PC, Settings, Devices now shows the relay's status and address and can save, reset or turn it off, asking first because that can disconnect the Mac. It marks the Mac's own row as This device, warns before you revoke it, speaks of your PC where it said this PC, and turns its controls off while the PC can't be reached. If the connection closes before the PC answers that revoke, Tjommie waits to hear from the PC and tells you if the Mac is still paired.
- On a Mac paired with a PC, Settings, Accounts has Use this Mac's Claude account: it opens a Claude sign-in for your PC in the Mac's browser, sends the code you paste back to the PC to add a second Claude subscription, and adds nothing if another Claude account there already uses that email.

## 0.7.1 — 2026-12-01

- On a Mac, a new Kiln glass theme lets the desktop show through Tjommie's window, blurred and warmed. Choose it in Settings, Appearance; Aegis stays the default. Kiln turns solid while Reduce transparency or Increase contrast is on in System Settings.
- On a Mac, Kiln's glass warms the window's frame while an agent needs you, dims it while Tjommie isn't the front window, and lights the selected sidebar row and the needs-you dot.
- On a Mac, dragging the empty top of most screens, including the browser panel's header, moves the window.
- On a Mac in full screen, the sidebar no longer keeps an empty gap where the window buttons were.
- Icon buttons now show their name when you hover over them.
- On a Mac, closing the window now keeps Tjommie running, with its icon in the menu bar and the Dock, so notifications keep arriving; a macOS notification tells you so once, when notifications are on. Click the Dock icon, or choose Open Tjommie from the menu bar icon, to bring the window back, or press Command-Q to quit. A full-screen window leaves full screen before it hides. In Settings, General you can make closing the window quit instead.
- On a Mac, Settings, General can start Tjommie when you log in. If macOS asks you to approve it, or turns it off after an update, the row says so and opens Login Items in System Settings.
- On a Mac, Tjommie checks GitHub for a newer version. When one is out, Settings, General and the menu bar icon offer it with a Download button; install it by replacing Tjommie in Applications.
- On a Mac, Settings, Notifications shows whether macOS lets Tjommie notify you, opens System Settings, and lets you turn notifications, their sound, and each kind (approvals, limits, routine failures, finished replies, failed turns) on or off. Muting routine failures on the Mac doesn't mark them as seen on your PC or phone.
- On a Mac, Tjommie uses text sizes and spacing made for macOS: a line under the chat header, more room between messages and turns, narrower bubbles for your messages, routine labels kept with their run, and a Compact spacing that now tightens the chat, the composer, the sidebar and Settings.

## 0.7.0 — 2026-11-30

- Tjommie now runs on a Mac with Apple silicon and macOS 15 or later, as a remote for Tjommie on your Windows PC: pair it with your PC, then chat with the PC's agents, send them files, approve or deny what they ask, stop a turn, watch or take over their browsers, and open PDFs. Download the disk image from the release and drag Tjommie into Applications. It isn't signed with an Apple Developer ID, so macOS blocks each new version once until you choose Open Anyway under Privacy & Security in System Settings, and then asks to let it use each key it saved: choose Always Allow. It doesn't update itself yet: a new version is a new disk image.
- On a Mac, Settings, then About, then Third-party notices lists the software Tjommie is made with and its licences.
- On a Mac, Tjommie's notifications come through Notification Center, and a click opens the chat or room they are about. Whether they make a sound is up to Tjommie's notification settings in System Settings.
- On a Mac, Tjommie starts with Pair with your PC: paste the pairing code from your Windows PC (Settings, then Devices, then Pair a device), and Tjommie pairs and connects. The PC switcher at the foot of the sidebar lists your PCs, forgets one, and pairs another.
- Connect to another computer… and Pair again now open a form for the other PC's pairing code, and Tjommie pairs and connects to it at once.
- When a file you attach can't be read, Tjommie now says why instead of saying the file changed.
- In dark mode, tables in an agent's replies and in Markdown files now have dark cells, so their text is readable.
- At the foot of the sidebar, a saved PC's name too long for the space now ends with … instead of running under the New agent button.

## 0.6.1 — 2026-11-30

- Your PC can now receive files sent to an agent's chat from your paired devices, up to 8 files and 200 MB per message. Each file lands in the agent's inbox folder without replacing a file already there, and Windows treats it as downloaded from the internet, so it warns before running it. Files that are never sent are removed after half an hour. Paired devices can attach files only by uploading them, never by naming a file on the PC.
- A paired PC's chat can now take attached files: pick them with Attach or drop them on the message box, and each one uploads to that PC with its progress shown, and a way to cancel or retry it. A PC that still runs 0.6.0 or earlier says to update it first.

## 0.6.0 — 2026-11-26

- Tjommie is now a native Windows app, written in Rust, and a much smaller download. Your agents, chats, settings and logins carry over.
- Tjommie has a new look, the Aegis design: a sidebar, a composer card, and agents that blink, narrow their eyes and look from side to side while they work, and look up while they wait for you. Their eyes keep still while the window is not in front.
- In a narrow window the sidebar shrinks to icons, and the browser panel and exchanges open over the chat instead of beside it.
- If Tjommie closes unexpectedly after running for at least a minute, Windows starts it again, and Tjommie tells you.
- An agent's browser now starts only when it is used, and rests while it is hidden.
- Agents' browsers start fresh after this update: sign in to sites again (saved logins still fill in).
- Your paired PCs, theme, text size and density carry over to the new app. Zoom starts at 100%.
- If you update from a version before 0.5.1, your paired PCs and appearance settings don't carry over: pair again and choose them again.
- Dictation now listens on the Windows default microphone; you can't choose another microphone in Tjommie in this version.
- Screen readers can't read the new app yet. Every control can be reached with the keyboard.
- The browser panel slides open with the live page moving with it; on a busy PC a still picture of the page slides instead.
- Paired devices and the panel use the same live view of an agent's browser.
- If Windows can't keep the Logins window out of screenshots and screen sharing, the window won't take a login.
- Saving a login now makes sure Windows kept the password, and says so if it didn't.
- File previews don't have search yet, a password-protected PDF can't be opened in the preview, a Markdown file's images aren't shown beside it, and an animated GIF or WebP image isn't previewed; use Download to open the file in another app.
- A PDF preview that takes more than half a minute to open or to show a page stops and offers Download instead.

## 0.5.1 — 2026-11-14

- Bots are now called agents throughout the app.
- Isolated mode can be set up again: the one-time check `tjommie-daemon accept-worker` now works on real Windows accounts. Run it from your own unlocked, signed-in session; it can take a few minutes, and it says plainly what went wrong if it can't finish.
- Tjommie now keeps a copy of your paired PCs and appearance settings, so the next update can carry them over.

## 0.5.0 — 2026-11-13

- The background service that runs your bots was rebuilt; bots, chats, settings and logins carry over, and a backup of your data is made the first time it starts.
- Paired devices can watch a bot's browser live instead of in snapshots.

## 0.4.2 — 2026-11-04

- Markdown tables keep readable columns and scroll sideways in chats and file previews; short files have simpler search controls.
- Aurora phone dialogs use solid backgrounds so the chat no longer shows through file previews and forms.
- New browsers and tabs open DuckDuckGo, matching address-bar searches, while existing pages stay open.
- Browser pages stay aligned when the app is zoomed; the toolbar has roomier tabs and aligned navigation.
- Saved logins lives in the browser's three-dot menu; menus and login dialogs keep browser control with you until you close the browser panel or resume the bot.

## 0.4.1 — 2026-11-03

- File cards and previews reuse the original compact styling and shared controls while keeping real content thumbnails.
- Developer teams, settings, voice and browser logins now use the app's existing cards, menus, fields and pill buttons.
- Chat, room and exchange composers and dismissible sign-in toasts match the original sizing, spacing and colours, with larger touch targets on phones.

## 0.4.0 — 2026-11-03

- Shared file cards now put real image, video, PDF and Markdown thumbnails above readable filenames, with download actions kept separate.
- Desktop file previews recover normally when you leave a chat and return.
- Chat, room and exchange inputs use aligned touch controls; voice settings open on demand and idle dictation guidance no longer fills the space below the input.
- Provider sign-in and account-check reminders are dismissible toasts with an account-settings shortcut instead of a permanent chat banner.
- Dark input hints are easier to read, and long file and project titles wrap inside dialogs.
- Developer team pages keep controls clear of the phone navigation, focus selected task details, and ask before archiving a team.
- Preview shared Markdown, images, PDFs, audio and video, and download delivered files on the device you are using.
- Markdown files can include explicitly shared companion images, with the same file permissions and cleanup as their document.
- Large Markdown files open in readable sections, and PDFs use bounded range reads with selectable text, search and zoom.
- Switching PDF pages no longer leaves text from the previous page.
- Shared files work when Windows uses a shortened folder path.
- Android downloads now ask where to save before transferring the file, reconnect securely after the picker closes, and cancel active transfers when the connection is lost.
- Android warns if a save provider keeps an incomplete file after cancellation or a failed download.
- Android dictation now asks for microphone permission on first use before checking local speech languages, while keeping denied permission and unavailable speech services blocked.
- Android voice controls show clearer speech-service errors and can request English (United States) language data without starting a recording.
- Quitting the desktop app now finishes shutdown after temporary file and speech cleanup.
- Full-screen phone dialogs keep their controls clear of system bars.
- Create project teams with bot roles, tasks and separate Git worktrees. Review and checks stay attached to the exact task commit before integration.
- Task helper replies continue in the original managed worktree and keep the task active until they finish.
- Settings now groups appearance, notifications, files, voice, diagnostics and About while preserving existing settings links.
- Choose larger text and compact spacing on each device; preview, copy or save a diagnostic report without raw logs or private conversation data.
- Dictate an editable message draft using supported local desktop or Android speech engines before sending it.
- View a bot's computer from a paired device, take control and return it to the bot with private-mode safeguards.
- Manage saved website logins on the host, with exact-site confirmation and private browser filling after Windows worker isolation is verified. Bots can ask you for a named login without reading its secret.
- Configured project checks use the same Windows worker isolation as bots when it is enabled.
- Isolated Windows launches support longer provider and review arguments while keeping their input private and their process trees tracked.
- Pending login operations are cancelled safely when the app closes or reconnects.
- Private sign-in console output stays hidden after browser control returns to a bot.
- Update paired devices together for the new connection protocol.

## 0.3.2 — 2026-10-30

### What's new

- The PC now shows notices when bots finish or work fails. Paired phones can receive matching done and failed alerts, including for routines and time limits.
- On the phone, choose separately whether to receive "A bot needs you", "A bot is done", and "Something failed" notifications.
- Tapping a notification about a room opens that room.
- Approval requests can still reach the phone after other notifications have used the hourly limit.
- The relay now carries done and failed alerts and keeps the room information needed to open the right conversation.
- Actions that change a PC or open its local files are available only when connected to that PC.
- The PC gives clearer update errors and recovers more reliably if its background service fails to stop. Phone push setup and removal are more reliable too.
- Updates and the Android APK are published on GitHub Releases.

## 0.3.0

- Use the phone over mobile data through the relay, with push alerts when a bot needs approval.
- Connect another PC, start the PC app when you sign in, and receive app updates automatically.
