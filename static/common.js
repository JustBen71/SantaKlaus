// neige qui tombe dans chaque carte
for (const card of document.querySelectorAll('.card')) {
  for (let i = 0; i < 40; i++) {
    const f = document.createElement('span');
    f.className = 'flake';
    f.style.cssText = `left:${Math.random() * 100}%;--s:${2 + Math.random() * 5}px;--d:${7 + Math.random() * 10}s;--delay:${-Math.random() * 17}s;--x:${(Math.random() - .5) * 80}px`;
    card.prepend(f);
  }
}

async function api(method, url, body, headers = {}) {
  const r = await fetch('/api' + url, {
    method, headers: { 'Content-Type': 'application/json', ...headers }, body: body && JSON.stringify(body),
  });
  if (!r.ok) throw new Error(r.status);
  const t = await r.text();
  return t ? JSON.parse(t) : null;
}

const esc = s => String(s).replace(/[&<>"']/g, c => `&#${c.charCodeAt(0)};`);
const $ = id => document.getElementById(id);
