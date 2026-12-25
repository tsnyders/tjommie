# Accounts

An account is how an agent reaches a provider. There are two kinds: the provider's own sign-in (a subscription), or an API key that you paste in. An API key is billed per use by the provider.

All accounts are in **Settings**, then **Accounts**.

## The five providers

| Provider | Own sign-in | API key |
|---|---|---|
| Claude | Yes, Tjommie opens the sign-in page | Yes |
| Codex | Yes, Tjommie opens the sign-in page | Yes |
| OpenCode | Yes, you sign in inside OpenCode | An Anthropic key (`sk-ant-…`) or an OpenCode key |
| Antigravity | Yes, you sign in inside Antigravity | A Gemini API key |
| OpenRouter | No | An OpenRouter key (`sk-or-…`), from openrouter.ai/keys |

Each provider needs its program on your computer. OpenRouter runs through OpenCode, so install OpenCode for it. If a program is missing, the account says so and shows where to get it.

Antigravity agents [run on Full auto only](chat-and-approvals.md#antigravity-runs-on-full-auto-only): they do not always ask before running commands. Use them only in folders you trust.

## Add a Claude or Codex subscription

1. Open **Settings**, then **Accounts**.
2. Choose **Add** for the provider, then **Subscription**.
3. Give it a name and choose **Add and sign in**.
4. Finish in your web browser. If the page did not open, choose **Open the page again**.

Tjommie keeps its own sign-in, separate from how you use these tools yourself. It never sees your password.

## Use the sign-in of OpenCode or Antigravity

1. Open a terminal. Run `opencode auth login` or `agy login`.
2. In Tjommie, choose **Add** for that provider, then **Use OpenCode's own sign-in** or **Use Antigravity's own sign-in**.
3. Choose **Check again**.

The sign-in belongs to the program. You sign out in the program, not in Tjommie. There can be one such account per provider. If Tjommie says "Sign-in not checked" and you are signed in, choose **Check again**.

## Add an API key

1. Choose **Add** for the provider, then **API key**.
2. Give the account a name (up to 60 characters) and paste the key.
3. Set a **Spending cap in dollars**.
4. Choose **Add key**.

The key is stored in Windows Credential Manager, or on your Mac. It is given only to the provider's own program. An account with a key uses only that key, even when you are also signed in inside OpenCode. Commands that an OpenCode or OpenRouter agent runs can see that key, so set a spending limit with the provider too.

## Several accounts

You can add more than one account per provider, for example a work one and a home one.

- **Make default** picks the account new agents use first.
- Each agent chooses its account in its settings.
- **Rename**, **Replace key** and **Remove** manage an account. Move its agents to another account before you remove it. Its usage history stays.
- On a Mac that is paired with a PC, **Use this Mac's Claude account** is also offered.

## When a subscription hits its limit

A Claude or Codex subscription has usage limits that reset after a while. You can add an API key account and set it as **Fallback** for that provider. Agents then carry on with the key until the limit resets. The key costs money.

The chat may also offer **Switch account** or **Add an account**. Switching starts a fresh session. The chat stays.

## Spending caps

Agents stop using an API key when its total spend reaches the cap. Choose **Raise cap** or **Edit cap** to change it.

The figure is an estimate from the prices Tjommie knows. It is not an invoice, and your provider's bill may be higher. A limit set at the provider is the safer guard.

Some models have no price that Tjommie knows. With an API key, it then asks you to choose a priced model.

## Limits

- OpenCode, Antigravity and OpenRouter show no usage limit windows.
- Before an agent can use a new provider, that provider needs an account.
