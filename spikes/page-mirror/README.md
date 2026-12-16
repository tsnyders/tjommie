# SP8 page-mirror spike

Throwaway spike: mirror the agent's browser page to a phone as a live DOM copy (rrweb), not pictures.
Not part of the npm workspaces, CI or any shipped code. Findings: `docs/superpowers/spikes/2026-12-16-sp8-page-mirror.md`.

```sh
npm install
SP8_CHROME=/path/to/chrome node run.mjs        # every phase (else a Chrome for Testing / Playwright cache path)
node run.mjs latency scroll                    # some phases: clip traffic latency typing scroll pinch safety layout sites
SP8_SITES=wikipedia,github node run.mjs sites  # some public pages
node smoke.mjs                                 # quick end-to-end check
```

- `relay.mjs` stands in for the daemon; `lib/recorder.js` is injected into every frame of the agent's browser;
  `phone/` is the replica page; `fixtures/` are local test pages (served on 127.0.0.1:47310).
- Results go to `out/` (gitignored). Layout screenshots go to the findings folder.
- Public pages are only visited, never logged into.
