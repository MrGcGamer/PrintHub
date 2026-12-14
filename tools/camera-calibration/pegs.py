# Nine square pegs, 10 mm wide, 90 mm apart, each a different height (front row lowest), as a
# binary STL. Writes to the path given as the only argument.
import struct, sys

def box(x0, y0, w, h):
    x1, y1 = x0 + w, y0 + w
    v = [(x0,y0,0),(x1,y0,0),(x1,y1,0),(x0,y1,0),(x0,y0,h),(x1,y0,h),(x1,y1,h),(x0,y1,h)]
    faces = [(0,2,1),(0,3,2),(4,5,6),(4,6,7),(0,1,5),(0,5,4),(1,2,6),(1,6,5),(2,3,7),(2,7,6),(3,0,4),(3,4,7)]
    return [(v[a],v[b],v[c]) for a,b,c in faces]

tris = []
for row in range(3):          # row 0 = front (low Y)
    for col in range(3):      # col 0 = left (low X)
        height = 10 + 12 * row + 4 * col
        tris += box(col * 90 - 5, row * 90 - 5, 10, height)

def normal(a, b, c):
    u = [b[i]-a[i] for i in range(3)]; w = [c[i]-a[i] for i in range(3)]
    n = (u[1]*w[2]-u[2]*w[1], u[2]*w[0]-u[0]*w[2], u[0]*w[1]-u[1]*w[0])
    l = sum(x*x for x in n) ** 0.5
    return tuple(x/l for x in n)

with open(sys.argv[1], 'wb') as f:
    f.write(b'PrintHub camera calibration pegs'.ljust(80, b' '))
    f.write(struct.pack('<I', len(tris)))
    for t in tris:
        f.write(struct.pack('<3f', *normal(*t)))
        for p in t:
            f.write(struct.pack('<3f', *p))
        f.write(b'\0\0')
