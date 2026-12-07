"""Fork: function prologues the translated units have no entry for (seeds for a LAN-capable EE library).

usage: missing_entries.py <units dir> <elf> [<out seeds>]

A function start is the instruction right after an unconditional end (`jr`, a tail-call `j`, `b`) and its delay slot (plus up to 3 padding nops) when one of
its first three instructions is `addiu sp,sp,-N`. The LAN code
paths call functions the pinned seed sets never reached ("no translated code" halts in Multi-LAN Race); adding every
such prologue as a seed lets the translator emit them. The output is in the translator's --entries format.
"""
import glob, re, struct, sys, collections
entries = set()
for f in glob.glob(sys.argv[1] + '/unit_*.cpp'):
    t = open(f, encoding='utf-8', errors='replace').read()
    entries.update(int(m.group(1), 16) for m in re.finditer(r'case \d+u: goto L_([0-9A-F]{8});', t))
d = open(sys.argv[2], 'rb').read()
phoff = struct.unpack_from('<I', d, 28)[0]; n = struct.unpack_from('<H', d, 44)[0]
miss = []


def ends(w):
    """An unconditional end of the previous function: `jr <reg>`, a tail call `j <target>`, or `b` (beq zero,zero)."""
    return (w & 0xFC1FFFFF) == 0x00000008 or (w >> 26) == 2 or (w >> 16) == 0x1000


for i in range(n):
    typ, off, va, pa, fs, ms, fl, al = struct.unpack_from('<8I', d, phoff + 32 * i)
    if typ != 1 or not (fl & 1): continue
    word = lambda o: struct.unpack_from('<I', d, off + o)[0]
    for o in range(8, fs - 4, 4):
        w = word(o)
        if (w >> 16) != 0x27BD or not (w & 0x8000): continue
        # The frame may be set up by the function's first, second or third instruction (`lui v0,..` first is common).
        for lead in (0, 4, 8):
            start = o - lead
            if lead and (start < 8 or word(start) == 0 or ends(word(start)) or (word(start) >> 16) == 0x27BD): break
            p = start - 4  # skip padding nops, then the delay slot must follow a jr ra
            pad = 0
            while p >= 8 and word(p) == 0 and pad < 3 and not ends(word(p - 4)): p -= 4; pad += 1
            if p >= 4 and ends(word(p - 4)):
                if va + start not in entries:
                    miss.append(va + start)
                break
print(len(miss), 'missing')
print(sorted(collections.Counter(a >> 20 for a in miss).items()))
if len(sys.argv) > 3:
    open(sys.argv[3], 'w').write(f'{len(miss)}\n' + ''.join(f'0x{a:08X}\n' for a in miss))
