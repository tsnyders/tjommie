import { rig, sleep } from "./lib/rig.mjs";
const r = await rig({ out: "out", log: (...a) => console.log("[relay]", ...a) });
try {
  await r.navigateMac(r.fixtures.origin + "/" + (process.argv[2] || "form.html"));
  await r.openPhone(process.argv[3] || "desktop");
  console.log("phone state", await r.evalPhone("JSON.stringify({events: __m.events, rebuilt: __m.rebuilt, csp: __m.csp, ready: __phone.ready(), title: __phone.doc() && __phone.doc().title})"));
  console.log("relay", JSON.stringify({ in: r.relay.stats.inBytes, ev: r.relay.stats.events, snaps: r.relay.stats.fullSnapshots, res: r.relay.stats.res }));
  await r.shot(r.phone, "out/smoke-phone.jpg"); await r.shot(r.page, "out/smoke-mac.jpg");
} finally { await r.close(); }
