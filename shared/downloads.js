// Real links. Starts with 0.9.2 baked in, then upgrades itself to whatever GitHub's latest release is.
// Markup: <a data-dl="windows|mac|android">, plus optional [data-version], [data-size="windows"], and [data-dl-main] = the visitor's own platform.
const REPO='tsnyders/tjommie', base=`https://github.com/${REPO}/releases/download/v0.9.2/`;
export const release={ version:'0.9.2', files:{
  windows:{url:base+'Tjommie-Setup-0.9.2.exe',size:'22.2 MB'}, mac:{url:base+'Tjommie-0.9.2-arm64.dmg',size:'27.7 MB'}, android:{url:base+'Tjommie-Android-0.9.2.apk',size:'8.1 MB'} } };
export function detectOS(){ const u=navigator.userAgent; if(/android/i.test(u))return'android'; if(/iphone|ipad/i.test(u))return'ios'; if(/mac/i.test(u))return'mac'; if(/win/i.test(u))return'windows'; return'other'; }
function paint(){
  document.querySelectorAll('[data-dl]').forEach(a=>{ const f=release.files[a.dataset.dl]; if(f) a.href=f.url; });
  document.querySelectorAll('[data-size]').forEach(n=>{ const f=release.files[n.dataset.size]; if(f) n.textContent=f.size; });
  document.querySelectorAll('[data-version]').forEach(n=>n.textContent=release.version);
}
export async function initDownloads(){
  document.documentElement.dataset.os=detectOS(); paint();
  try{
    let j=JSON.parse(sessionStorage.getItem('tj-release')||'null');
    if(!j){ const r=await fetch(`https://api.github.com/repos/${REPO}/releases/latest`); if(!r.ok) return; const d=await r.json(); j={v:d.tag_name,a:d.assets.map(x=>({n:x.name,u:x.browser_download_url,s:x.size}))}; sessionStorage.setItem('tj-release',JSON.stringify(j)); }
    const pick=(k,re)=>{ const a=j.a.find(x=>re.test(x.n)); if(a) release.files[k]={url:a.u,size:(a.s/1048576).toFixed(1).replace(/\.0$/,'')+' MB'}; };
    pick('windows',/^Tjommie-Setup-.*\.exe$/); pick('mac',/arm64\.dmg$/); pick('android',/\.apk$/); release.version=j.v.replace(/^v/,''); paint();
  }catch{ /* offline or rate limited: the baked-in links still work */ }
}
