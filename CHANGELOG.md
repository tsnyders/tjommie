# Changelog

## Unreleased

- On a Mac, deleting an agent now also closes its browser and removes its browser data, such as cookies and sign-ins, right away. Before, they stayed until Tjommie was next started. Turning an agent's browser off now closes it right away too.

## 0.10.1 — 2026-12-30

- The browser panel no longer shows a page as green stripes. Newer versions of Chrome can send the page's picture in a form that Tjommie read wrongly.

## 0.10.0 — 2026-12-30

- Paste a screenshot straight into an agent's chat: copy it, then press Ctrl+V (⌘V on a Mac) in the message box. You no longer have to save it as a file first.
- An agent can ask you a question with answers to tap. Pick one, or choose "Something else" and answer in your own words. The card then folds and keeps your answer. A phone or computer still on 0.9.2 shows the question as plain text, and you answer by typing.
- While an agent works, its steps are one line that says what it is doing now. When it is done, the line says how many steps it took and how many failed. Click or tap the line to see them all.
- On a Mac, video and sound play in the file preview. Before, the Mac app could not play them.
- New setting, off at first: Settings, General, "Keep this computer awake while agents work". The computer stays awake only while an agent on it is working. The screen can still turn off, and closing a laptop still puts it to sleep.
- Switching an agent to Full auto while it works now takes effect at once: it stops asking for approval. Before, it kept asking until its next message.
- Picking an @name with the mouse, in a chat or a room, keeps the cursor in the message box, so you can type on. Before, what you typed next was lost.
- On a Mac, you can sign in with Google and to other sites that refuse a browser an app controls ("This browser or app may not be secure"). Press "Sign in with Chrome" in the browser panel, or in the menu under its key button. A normal Chrome window opens for that agent, you sign in there and press Done, and the agent's tabs come back signed in.
- In a narrow window, the line "is working. Your message joins this turn…" goes onto a second line instead of running out past the message box.
- On a Mac, the browser panel keeps up when you scroll or move the mouse in a page. Before, it could fall seconds behind, or stand still until the page stopped moving.
- In the file preview, Tab after a click in the video or sound player goes on to Expand, Download and the close cross.
- When you take over an agent's browser, the agent asks you to choose "Return to agent" when you are done, which is the button's real name. Before, it named the wrong button.
- On a Mac, the key menu in the browser panel says that saved logins aren't available there yet. Before, it said "This PC" confirms the site before it fills one in.
- The help text for Own folder says that Claude agents ask before most shell commands. Before, it said each one, but Claude Code runs a few harmless ones, such as listing files, without asking.
- A Claude agent can read a very long web page. Before, the page's text was too large to hand over directly and landed in a file the agent may not open, so it saw nothing of the page.
- On a Mac, clicking Google Chrome in the Dock opens your own Chrome while agents browse. Before, agents ran your Chrome too, and the Dock could pick one of their hidden windows instead of yours. They now have their own copy of Google Chrome Beta, which Tjommie downloads from Google the first time an agent needs it: about 300 MB, and about 800 MB on your disk.
- On a Mac, an agent's browser closes a minute after the agent finishes, unless its panel is open or you have control of it. Its pages reload when it opens again. Before, it stayed open until you quit Tjommie.

## 0.9.2 — 2026-12-24

- **Update Tjommie on every phone and paired computer before you add an account for one of the new providers.** A phone or computer still on 0.9.1 can't load your accounts and agents once there is one.
- Three new providers for your agents: OpenCode, Antigravity and OpenRouter. Add an account in Settings, Accounts, then choose the provider and model in the agent's settings. OpenCode takes its own sign-in, an OpenCode key or an Anthropic key. Antigravity takes its own sign-in or a Gemini key. OpenRouter takes an OpenRouter key and runs through OpenCode.
- Antigravity agents run on Full auto only, because Antigravity does not always ask before it runs a command. Tjommie says so and does not start one on another autonomy.
- OpenCode and OpenRouter agents can't use OpenCode's own timed jobs, helper agents or worktrees, because OpenCode starts those without asking you. Use Tjommie's routines and project teams instead.
- An agent on an account you just added with a key works right away. Before, it stayed on "Needs setup" until you chose Check again or restarted Tjommie.
- When two agents that share a key account start at the same moment, the second one waits its turn and then runs. Before, its message failed.
- Prompt caching is always on, so an agent's follow-up messages cost much less. With Claude, and with Claude models through OpenRouter or an Anthropic key in OpenCode, Tjommie asks to keep the conversation cached for an hour where it can. The other providers decide for themselves.
- There is a user guide: how to start, accounts, chats, routines, costs, prompt caching, and which model to choose for which job. It is in the `docs/guide` folder on GitHub.
- New agent and agent settings: "Account and model" is no longer printed over by its own value in a narrower window, and more of the value shows. The Autonomy choice goes onto a second line instead of sticking out of its card.
- Agent settings: Save changes and Cancel stay whole at every window width. Before, a middle-sized window cut them off at the right edge.
- Longer text boxes, such as "What should this agent do?", grow with what you type, up to eight lines, instead of cutting through the second line.
- New agent warns right away when a name is longer than 40 characters.
- In dark mode, the close cross on dialogs is clearly visible.
- Settings, Logins keeps its message readable at small window sizes, with its buttons underneath. On a Mac it says plainly that Logins isn't available yet, without Windows wording or buttons that can't work.
- Each Settings page now opens at the top.
- Settings, About shows the connected host's app version instead of "Unknown".
- The message box no longer shows a microphone where dictation isn't available, such as on a Mac.
- The browser panel's details say that each agent has a browser profile of its own, separate from yours.
- If an agent uses an AI provider that only a newer Tjommie knows, it stays in your list with its chat readable, and says to update Tjommie, instead of stopping the lists from loading. This prepares the PC, Mac and Android apps for the new providers to come.

## 0.9.1 — 2026-12-23

- On a Mac, the app is smaller: the older built-in browser it no longer used is gone. Agents keep browsing in the Google Chrome you already have.
- Pausing an agent that uses Claude now also stops what it started in the background, such as a running command. Before, that work could carry on after Pause.
- On a Mac, a web page in an agent's browser can no longer open your mail app or any other app. The page stays where it is and the panel says what happened. Pages that ask to record the screen are refused at once.
- New agent: switching to another provider and back while its models are still loading no longer leaves the model empty.
- In a narrow window, the New agent and agent settings forms fit instead of being cut off, the Agents screen shows its whole title, filter, search and New agent button, and a chat's microphone and Send buttons stay in view.

## 0.9.0 — 2026-12-22

- On a Mac, agents now have a browser. They can open pages, read them, click, type, fill in forms, and upload and download files. It runs on the Google Chrome you already have, which stays invisible: no Chrome window, Dock icon or Cmd+Tab entry. Each agent gets a Chrome profile of its own, apart from yours. Without Chrome, the browser stays off and the panel says Chrome is needed; Tjommie never downloads it.
- On a Mac, the browser panel shows the agent's page live and sharp. Choose Take control to click, scroll and type in the page yourself, and to copy and paste text between the page and your other apps, then Return to agent.
- On a Mac, agents' browsers are built to cope with real sites: pages that never stop loading ads, cookie banners, long pages, and links or buttons that are partly covered.
- On a Mac, Tjommie now updates itself: it downloads the new version, checks it is genuine and newer, and swaps it in when you choose Restart or next quit. It only does this from the Applications folder, and says so when it can't. Settings, About shows the same update status as Settings, General. Version 0.8.2 can't do this yet, so install 0.9.0 by hand from the disk image.
- On the Android app, the browser pane now only lets you watch what the agent is doing. Taking control of the page and typing into it from the phone are gone for now; use Tjommie on your PC or Mac for that.
- The Android app now lists the software it includes under Settings → Third-party notices: the open-source JavaScript and Android libraries, each with its licence, and Google's Play services, Firebase and ML Kit libraries with the terms they are under. It used to show only PDF.js.

## 0.8.2 — 2026-12-15

- On a Mac, Delete agent in an agent's settings deletes the agent again. It used to wait almost a minute and then fail, so it looked as if nothing happened. Switching an agent's browser off no longer waits either.
- On a Mac, VoiceOver and other accessibility tools can type into the message box (they took it for a pop-up button), and pressing a button through them, such as the Settings gear, works.
- On a Mac, opening the Tjommie disk image shows the app beside the Applications folder with an arrow, so it's clear to drag Tjommie into Applications.

## 0.8.1 — 2026-12-14

- On a Mac, you can bring agents over from another computer's copied Tjommie data folder: choose Import from a folder when you first set up, or use Settings > Agents > Import agents. They arrive asking before they act, their routines paused, and without the old computer's sign-ins; agents made on a Windows PC get folders on this computer instead.

## 0.8.0 — 2026-12-13

- On a Mac, a command a Claude agent moved to the background now stops when you stop the agent, pause it, delete it or quit Tjommie, and when an idle agent's CLI closes.
- Pausing an agent now also closes its CLI, straight away or once the current turn ends. The next turn picks up the same conversation.
- On a Mac, Settings opens in its own window, from ⌘, or the gear beside the PC switcher in the sidebar. Opening it again brings the same window forward.
- On a Mac, Tjommie has a full menu bar, including an Agent menu with New Agent, New Room, Approve (⌘↩), Deny (⌘⌫) and Show Browser (⇧⌘B). Approve and Deny answer the waiting request in the chat on screen, and pressing ⌘↩ or ⌘⌫ while you type never approves or denies anything.
- On a Mac, the Dock icon shows how many approvals are waiting for you, even while the window is hidden or minimised.
- On a Mac, files you send to an agent are marked as downloaded, so macOS warns before they are opened.
- On a Mac, Claude, Codex and other CLIs installed through nvm (newest version), fnm, Volta or asdf are now found.
- On a Mac, when Claude or Codex is installed both by its own installer and through Homebrew, Tjommie now runs the installer copy, the one Terminal runs, instead of an older Homebrew one.
- Importing a database copied from a Windows PC now says why it can't be used on a Mac.
- On a Mac, Tjommie now runs its own agents service, so it works without a Windows PC. A copy of Tjommie that doesn't include the service still connects to your PC as before.
- Test and dev builds on GitHub reuse earlier Rust builds, so checks on a pull request finish sooner. Release builds stay clean builds.
- On a Mac, Codex agents in their own folder run without any sandbox setup, because Codex uses macOS's own sandbox there. Accounts no longer shows the Windows sandbox note or the "Set up Codex's sandbox" button on a Mac.
- On a Mac, signing a Claude account out or removing it also clears its sign-in from the Keychain, and a Claude account folder made fresh no longer picks up an old Keychain sign-in. Other Claude sign-ins are left alone.
- On a Mac, Claude and Codex installed with Bun, pnpm, mise, asdf, Claude's own installer, or any nvm Node version (not only the newest) are now found.
- On a Mac, when Claude Code or Codex isn't installed, Tjommie suggests Claude's installer script and `brew install --cask codex` instead of npm.
- Tjommie's release builds are now optimised across crates (thin link-time optimisation), so the app and daemon files are smaller: about 8–10% on Windows and 25% on a Mac.
- On a Mac, Tjommie runs your agents on the Mac itself, listed first in the sidebar as "This Mac". They run under your Mac account, with your files, and Tjommie says so above the New agent form and in Settings and Diagnostics; Login Vault and Project Review stay off for now.
- New agents made on "This Mac" start at "Always ask", so they check with you first. Agents made on a Windows PC start as before.
- On a Mac, you can pair your phone with the Mac itself, over Wi-Fi or through the relay, and answer its approvals from the phone. If macOS asks whether Tjommie may use your local network, it now says why.
- The Mac release now carries the agents service inside Tjommie.app, and publishes the debug symbols of the Mac app and the service as Tjommie-<version>-macos-symbols.zip.
- On a Mac, the note that agents run under your Mac account no longer floats over the top of every screen. It now sits above the New agent form, where it never covers the Name field or a chat's model line.
- On a Mac, Tjommie no longer uses Windows words: Codex's Own folder now says "home folder", Settings → General says "another computer", and the models menu and phone pairing say "this Mac".
- New agent: switching Account and model to the other provider now picks that provider's default account and model straight away, and the row's header follows. Switching back brings back what you had chosen.

## 0.7.2 — 2026-12-04

- On a Mac, Settings now opens while your PC is off. Logins, Agents, Accounts, Usage and Devices belong to the PC, so each says why it can't be reached and offers Try again, or says it is connecting while it tries.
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
