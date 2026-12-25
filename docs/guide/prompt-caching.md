# Prompt caching

Every time you send a message, the model reads the whole conversation again. With prompt caching, the provider keeps the part it has already read and charges much less to read it again.

There is nothing to switch on. Tjommie asks for caching, or the provider does it by itself.

## How long the cache lasts

| Account | Lifetime |
|---|---|
| Claude with an API key | 1 hour |
| OpenRouter | 1 hour is requested. What you get depends on the model behind it |
| OpenCode with an Anthropic key | 1 hour, or the standard 5 minutes for Claude Haiku 5.5 and models whose price Tjommie does not know |
| Claude subscription, OpenCode Go, Codex, Antigravity | The provider decides |

## What to expect

These figures were measured on 24 December 2026 with short chats of 3 messages and a large starting prompt (about 37,000 to 48,000 tokens).

- Claude Haiku 5.5: each follow-up message cost about 90% less. The first message costs more, because storing for one hour costs twice the normal input price. Over 3 messages the saving was 27% to 29%.
- From list prices we calculate that the saving passes 50% at about 5 messages and reaches about 70% at 10. This part is calculated, not measured.
- After a pause of 6 minutes, the one hour cache still worked.
- OpenRouter with a Gemini model: 60% less over 3 messages.
- Antigravity with its own sign-in: 63% of the input was read from the cache. There is no price per message there.
- Codex (GPT-6 Luna, 25 December 2026, about 14,000 tokens): each follow-up message cost about 90% less. Over 3 messages the saving was about 60%.

Your results depend on the model, the length of the chat and how often you pause.

## What breaks the cache

- More silence than the cache lifetime (more than an hour for Claude).
- Changing the model, the account or the agent's instructions. Changing its autonomy or folder does the same.
- Very short prompts are not cached at all. Each provider has a minimum size.

The next message after a break costs the full price once, then caching starts again. With a long chat that can be a lot: in one test, a single line sent to an old agent with about 250,000 tokens of chat cost about $1. For a new subject, a new agent with an empty chat is much cheaper.

## Learn more

- [Claude: prompt caching](https://platform.claude.com/docs/en/build-with-claude/prompt-caching)
- [OpenAI: prompt caching](https://developers.openai.com/api/docs/guides/prompt-caching)
- [Google Gemini: caching](https://ai.google.dev/gemini-api/docs/caching)
- [OpenRouter: prompt caching](https://openrouter.ai/docs/guides/best-practices/prompt-caching)
