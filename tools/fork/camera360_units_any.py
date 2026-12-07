"""Fork: scripts/camera360_units.py on a translation with more entries than the pinned one (the LAN seeds).

usage: camera360_units_any.py <v200|spec2> <translated units folder> <fresh output folder>

The pinned script refuses a hooked unit whose whole text differs from the pinned translation. Extra entries change those
texts (new case labels, so a call's entry index into its callee's unit moves), so this accepts any text for them, takes
each call line with the entry index the new translation gives (everything else on the line must match), and keeps every
other check: each hook statement must be found exactly once, and the output must be the input plus exactly the
insertions.
"""
import dataclasses
import hashlib
import re
import sys
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parents[2] / 'scripts'))
import camera360_units as c  # noqa: E402

target, source, output = sys.argv[1], Path(sys.argv[2]), Path(sys.argv[3])


def retarget(site, text):
    if not isinstance(site, c.CallSite):
        return site
    before, entry, after = re.fullmatch(r'(.*\(c, )(\d+)(u, depth.*)', site.line, re.S).groups()
    found = re.findall(re.escape(before) + r'\d+' + re.escape(after), text)
    if len(found) != 1:
        raise SystemExit(f'the call line of {site.place} occurs {len(found)} times')
    return dataclasses.replace(site, line=found[0])


units = []
for unit in c.TARGETS[target]:
    text = (source / unit.name).read_text(encoding='ascii')
    units.append(dataclasses.replace(unit, sha256=hashlib.sha256(text.encode('ascii')).hexdigest(),
                                     sites=tuple(retarget(site, text) for site in unit.sites)))
units = tuple(units)
receipt = c.make_units(target, source, output, {target: units})
print('hooked', [unit['unit'] for unit in receipt['units']])
