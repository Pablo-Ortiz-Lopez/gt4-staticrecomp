"""Fork: scripts/spec2_aspect_patch.py produce with a locally built translator and local seeds (same checks otherwise).

usage: spec2_aspect_fork.py <translator> <seeds> <base units> <fresh output>
"""
import subprocess, sys, json
from pathlib import Path
ROOT = Path(__file__).resolve().parents[2]
sys.path.insert(0, str(ROOT / 'scripts'))
import spec2_aspect_patch as a

translator, seeds, base_units, output = map(Path, sys.argv[1:5])
if output.exists():
    raise SystemExit(f'{output} exists')
original = (ROOT / a.DERIVED_ELF).read_bytes()
pin = json.loads(a.ELF_PIN.read_text(encoding='utf-8'))['derived']
if a.sha256_bytes(original) != pin['sha256']:
    raise SystemExit('derived ELF differs from its pin')
patched = a.patch_elf(original)
output.mkdir(parents=True)
(output / 'SCUS_974.36.aspect.elf').write_bytes(patched)
print('patched elf', a.sha256_bytes(patched)[:16], '(pin ef8087684738a438)')
generated = output / 'generated'
r = subprocess.run([str(translator), str(output / 'SCUS_974.36.aspect.elf'), '--out', str(generated), '--entries', str(seeds)],
                   capture_output=True, text=True)
if r.returncode:
    raise SystemExit(r.stderr or r.stdout)
base = a.inventory(base_units)
records = a.inventory(generated)
by = {x['name']: x for x in base}
changed = sorted(x['name'] for x in records if x != by[x['name']])
expected = sorted({a.unit_holding(generated, p.address) for p in a.PATCHES})
print('changed', changed, 'expected', expected)
if changed != expected:
    raise SystemExit('unexpected changes')
