# Draws the bed outline and the pegs with the camera fitted by fit.py onto both frames, at 2x,
# as a check that the fit holds beyond the points it was fitted to.
import numpy as np, cv2
q = np.load("q.npy")
C = [38.0, 128.0, 218.0]
H = {(0,0):10,(1,0):14,(2,0):18,(0,1):22,(1,1):26,(2,1):30,(0,2):34,(1,2):38,(2,2):42}
def proj(pts):
    K = np.array([[q[6],0,320],[0,q[6],180],[0,0,1]], float)
    out, _ = cv2.projectPoints(np.array(pts, float), q[0:3], q[3:6], K, np.array([q[7],q[8],0,0,0]))
    return out.reshape(-1,2)
for name, zbed, out in [("layer-193.jpg", 193*0.2, "l193-overlay.png"), ("Done.jpg", q[9], "done-overlay.png")]:
    img = cv2.imread(name)
    img = cv2.resize(img, None, fx=2, fy=2)
    K2 = 2
    def poly2(pts3, color):
        dense=[]; n=len(pts3)
        for i in range(n):
            a,b=np.array(pts3[i]),np.array(pts3[(i+1)%n]); dense += [a+(b-a)*t for t in np.linspace(0,1,40)]
        p=(proj(dense)*K2).astype(np.int32)
        cv2.polylines(img,[p],False,color,1,cv2.LINE_AA)
    z = -zbed
    poly2([(0,0,z),(256,0,z),(256,256,z),(0,256,z)], (0,255,255))
    for (c,r),h in H.items():
        x0,y0 = C[c]-5, C[r]-5
        for zz in (z, z+h):
            poly2([(x0,y0,zz),(x0+10,y0,zz),(x0+10,y0+10,zz),(x0,y0+10,zz)], (0,255,0))
        for dx,dy in ((0,0),(10,0),(10,10),(0,10)):
            a=proj([(x0+dx,y0+dy,z),(x0+dx,y0+dy,z+h)])*K2
            cv2.line(img, tuple(a[0].astype(int)), tuple(a[1].astype(int)), (0,255,0), 1, cv2.LINE_AA)
    cv2.imwrite(out, img)
print("ok")
