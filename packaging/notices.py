"""Refresh the bundled dependency disclosures from the locked Cargo packages."""
import hashlib
import json
from pathlib import Path
import subprocess

ROOT = Path(__file__).resolve().parents[1]
packages = {}
for target in ('aarch64-apple-darwin', 'x86_64-unknown-linux-gnu', 'x86_64-pc-windows-gnu'):
    metadata = subprocess.check_output(['cargo','metadata','--format-version','1','--locked','--filter-platform',target], cwd=ROOT)
    for pkg in json.loads(metadata)['packages']:
        if pkg['source']:
            packages[pkg['id']] = pkg
texts = {}
lines = ['MyVoice 0.1.0 | Rust package notices',
         'Locked dependency inventory across all three targets, including optional/build dependencies.',
         'Some listed packages may not be linked into a given executable. See also notices/ and LICENSE.',
         'Symphonia is unmodified MPL-2.0 code. Source for each dependency is available at its versioned URL below.', '']
for ident, p in sorted(packages.items()):
    folder = Path(p['manifest_path']).parent
    files = [f for f in sorted(folder.iterdir()) if f.is_file() and f.name.lower().startswith(('licen','copying','notice','copyright','unlicense'))]
    if p['name']=='epaint_default_fonts':
        files.extend(sorted((folder/'fonts').glob('*.txt')))
    refs=[]
    for path in files:
        s=path.read_text(errors='replace').strip()
        if not s:
            continue
        tag=hashlib.sha256(s.encode()).hexdigest()[:16]
        texts[tag]=s
        refs.append(tag)
    title = f"{p['name']} {p['version']} | {p['license']}"
    lines.extend([title,', '.join(p['authors']),f"https://crates.io/api/v1/crates/{p['name']}/{p['version']}/download",'Notices: '+(', '.join(refs) if refs else 'See common licenses and upstream notices.'),''])
lines.append('License texts and notices (deduplicated)')
for tag,body in sorted(texts.items()):
    lines.extend(['',f'--- {tag} ---',body])
(ROOT/'notices'/'Rust-dependencies.txt').write_text('\n'.join(line.rstrip() for line in '\n'.join(lines).splitlines())+'\n')
print('Cargo package notices:',len(packages),'distinct license/notice texts:',len(texts))
