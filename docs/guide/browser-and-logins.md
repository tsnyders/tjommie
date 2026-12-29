# The browser and saved logins

An agent can have its own web browser. You watch the same pages it sees, and you can take over.

## Turn it on

1. Turn on **Browser** in the agent's settings.
2. Open the panel with the panel button, **Ctrl+B**, or **Open browser** in the chat's **More** menu. On a Mac, use **⇧⌘B**.

On Windows the browser uses Microsoft Edge WebView2, which is built into Windows 11. On a Mac it uses its own copy of Google Chrome Beta, never your own Google Chrome. Tjommie downloads it from Google the first time an agent needs it: about 300 MB, and about 800 MB on your disk. The browser closes a minute after the agent finishes, or after ten minutes if you have control of it, and stays open while its panel shows it. Its pages reload when it opens again.

Each agent has its own browser profile, separate from yours.

## Take control

1. Choose **Take control** before you click or type.
2. Do your part, for example a sign-in or a code from your phone.
3. Choose **Return to agent**.

## Sign in with Chrome (Mac)

Google and some other sites refuse sign-in in a browser an app controls ("This browser or app may not be secure"). An ordinary Chrome window is allowed:

1. Choose **Sign in with Chrome** in the browser panel, or in the menu of its key button. A Chrome window opens with the agent's pages.
2. Sign in there. Leave the window open.
3. Choose **Done** in the panel. It takes about half a minute, then the agent's pages load again, signed in.

Text you typed in a page but did not send is lost. The agent waits while you sign in.

## Saved logins (Windows)

1. Open **Settings**, then **Logins**, and choose **Unlock on host**.
2. Choose **New login on host**. A separate Logins window opens.
3. Enter **Login name**, **Exact HTTPS origin**, **Username** and **Password**, then **Save login**.
4. In the browser panel, use the key button: **Fill a saved login**, **Saved logins** or **Manage logins**.

Before it fills anything, Tjommie asks you to confirm the exact website. The username and password do not appear in the main window or in a chat. An agent can only ask you to pick a login by name. It cannot read it.

## Limits

- Saved logins are not available on a Mac.
- **Sign in with Chrome** is not available on Windows yet.
- On the phone you can watch the browser, but not control it.
