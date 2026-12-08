# Tjommie demo video edit: short design

Status: approved by the owner on 2026-11-27. Size: a small piece of work. Track: Digital Clouds (recommended with the
approval question; the owner may change it).
Follows `2026-11-27-demo-video-design.md`, which still governs the recording rules (window-only capture, no account
details, agent colours, privacy checks).

## Intent

Make the two app demos (16:9 and 9:16, about 30 seconds) feel like a modern AI product ad, with background music,
typing sounds and click sounds.

## Owner's decisions

- Free tools only: no credits and no account.
- The opening clips are posted separately and are not part of these videos.
- Music comes from Mixkit; the owner picks from the choices offered.

## Approaches

| Approach | Trade-off |
|---|---|
| **HyperFrames, run locally (picked)** | Free, no account, driven from code, repeatable. Renders on this PC |
| DaVinci Resolve (free) | A real timeline to drag, but no MCP in the free edition, so editing is manual |
| Blender | Free with an MCP, but smooth type and camera moves take much more work |

## Storyboard

| Time | On screen | Headline | Sound |
|---|---|---|---|
| 0-3 s | Headline alone on graphite, words arriving | Your PC keeps working | music starts |
| 3-8 s | Agents; slow glide toward the cards | A team of AI agents on your PC | |
| 8-18 s | Message typed, sent, approval card, Approve | You decide what they may do | keys, clicks |
| 18-23 s | One agent asking another | They hand work to each other | clicks |
| 23-26 s | Routines | Work that runs on a schedule | click |
| 26-30 s | End card | Tjommie, free and open source for Windows 11, uses your own Claude or Codex account, link | music fades |

## Style

- Dark stone background, Archivo Expanded ExtraBold headlines, generous space (as in `design/claude-design/aegis/`).
- Camera moves are slow and eased, and follow the action. Ochre keeps its one meaning, "waiting for you".
- Cuts land on the music's beat (`hyperframes beats`).
- Sound is the chosen track, key presses and clicks. No other effects.

## New recording

- The app's own zoom enlarges text for phones. Test first that it works under the recorder and still lays out well.
- Log each keystroke's time, as clicks are logged already, so sounds are placed from the log.
- Give the approval fixture a rule, so the card no longer says "Always allow isn't available".
- Choose a window size for the vertical take at which the exchange panel does not cut off text.

## Sharpness limit

The app cannot be recorded larger than the 1920 by 1080 display, so camera zooms stay gentle (about 1.3 times at most).
If the graphics card offers a virtual 4K mode and the owner turns it on for the recording, zooms can be closer. That is
the owner's choice; nothing changes Windows settings for them.

## Where things live

- Edit project: `C:\TjommieDemo\edit`. Music: `C:\TjommieDemo\music`. Neither goes into the repository: it is public,
  and the music may not be passed on as files.
- Clicks: the Pixabay-licensed file bundled with the `media-use` skill.
- Typing (owner, 2026-11-27, a "thocky" Panda switch): the Holy Panda press and release recordings of `tplai/kbsim`
  (MIT, copyright Thomas Lai), in `C:\TjommieDemo\sfx\holypanda` with its `LICENSE.md`.
- Owner, 2026-11-27: the tall cut may zoom up to about 1.6 times on the message box and approval card, giving up a
  little sharpness for legibility. The wide cut stays at 1.3 or less.
- `scripts/demo-video.ts` keeps its `scan` command; its `edit` command is replaced and removed before any commit.

## Music licence (Mixkit Stock Music Free License, read 2026-11-27)

Allowed: social media videos and online marketing ads, including trimming. Not allowed: TV, radio, video games, CDs or
DVDs, remixing, or registering the music with a rights service. Forward any copyright claim to Mixkit.

## Checks before handing over

1. The earlier frame check and byte scan, on both videos.
2. A draft render for the owner to watch and hear before the final render.
3. HyperFrames usage reporting stays off.

## Left to the builder

Easing, timing within each scene, headline animation, sound levels, and which 30 seconds of the track to use.
