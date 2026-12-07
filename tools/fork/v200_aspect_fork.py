"""Fork: scripts/aspect_elf_patch.py produce with a locally built translator (v2.00; same patch table and seed set).

usage: v200_aspect_fork.py <translator> <reconstructed SCUS_973.28.elf> <fresh output>

The ELF must be the pinned reconstruction (scripts/ee_producer.py prepare, from the owner's CORE.GT4). The patched
derivative is translated with the pinned slice208 seed set (docs/inputs/slice208-ee-entries.txt); every seed must
resolve and no unsupported-code stop may be emitted. scripts/camera360_units.py then checks the hooked units against
their pinned hashes.
"""
import json
import subprocess
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
sys.path.insert(0, str(ROOT / 'scripts'))
import aspect_elf_patch as a  # noqa: E402
import ee_entries  # noqa: E402
import ee_producer  # noqa: E402

translator, elf, output = map(Path, sys.argv[1:4])
if output.exists():
    raise SystemExit(f'{output} exists')
original = elf.read_bytes()
if a.sha256(original) != a.ELF_SHA256:
    raise SystemExit('the ELF differs from the pinned reconstruction')
patched = a.patch_elf(original)
seed_file, seeds, pin = ee_entries.seed_set_pin(a.SEED_SET)
ee_entries.check_seeds_executable(patched, seeds)
output.mkdir(parents=True)
patched_path = output / 'SCUS_973.28.aspect.elf'
patched_path.write_bytes(patched)
log_path = output / 'generation-aspect.log'
with log_path.open('xb') as log:
    subprocess.run([str(translator), str(patched_path), '--out', str(output / 'generated'), '--stats', '--entries',
                    str(seed_file)], stdout=log, stderr=subprocess.STDOUT, check=True, timeout=1200)
stats = ee_entries.parse_stats(log_path.read_text(encoding='utf-8', errors='replace'))
table, sources = ee_entries.read_generated_sources(output / 'generated')
resolved, failures = ee_entries.verify_resolution(table, sources, seeds)
if failures:
    raise SystemExit(f'unresolved seeds: {failures}')
stops = sum(text.count('stop(c,') for text in sources.values())
if stops:
    raise SystemExit(f'{stops} unsupported-code stops')
receipt = {'patched_elf_sha256': a.sha256(patched), 'seed_set': a.SEED_SET, 'seed_pin': pin, 'stats': stats,
           'resolved_seeds': len(resolved), 'translator': ee_producer.identity(translator),
           'generated': ee_producer.generated_inventory(output / 'generated')}
(output / 'fork-aspect-generation.json').write_text(json.dumps(receipt, indent=1), encoding='utf-8')
print('patched elf', receipt['patched_elf_sha256'][:16], 'stats', stats, 'pinned stats', pin.get('stats', pin))
