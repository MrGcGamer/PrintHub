# Fits one fixed camera to peg-top centres seen in two frames at different bed heights.
# Peg layout assumes OrcaSlicer centred the object on the 256 mm bed (centres 38/128/218 mm);
# a different placement only shifts the fitted camera in X/Y by the same amount.
import numpy as np, cv2
from scipy.optimize import least_squares
C = [38.0, 128.0, 218.0]
H = {(0,0):10,(1,0):14,(2,0):18,(0,1):22,(1,1):26,(2,1):30,(0,2):34,(1,2):38,(2,2):42}
# (col,row) -> pixel of the top-face centre, read off the 2x grids.
l193 = {(0,0):(67,213),(1,0):(110,240),(2,0):(231,309),(0,1):(194,179),(1,1):(280,190),
        (2,1):(438,206),(0,2):(295,155),(1,2):(388,157),(2,2):(518,168)}
done = {(0,0):(76,279),(1,0):(124,330),(0,1):(197,241),(1,1):(281,268),(2,1):(431,307),
        (0,2):(296,207),(1,2):(387,220),(2,2):(515,234)}
Z193 = 193 * 0.2
def points(frame, zbed):
    obj = np.array([[C[c], C[r], H[(c,r)] - zbed] for (c,r) in frame], float)
    img = np.array([frame[k] for k in frame], float)
    return obj, img
def project(p, obj):
    rvec, tvec, f, k1, k2 = p[0:3], p[3:6], p[6], p[7], p[8]
    K = np.array([[f,0,320],[0,f,180],[0,0,1]], float)
    out, _ = cv2.projectPoints(obj, rvec, tvec, K, np.array([k1,k2,0,0,0], float))
    return out.reshape(-1,2)
def residuals(q):
    p, zdone = q[:9], q[9]
    o1, i1 = points(l193, Z193); o2, i2 = points(done, zdone)
    return np.concatenate([(project(p,o1)-i1).ravel(), (project(p,o2)-i2).ravel()])
best = None
for f in (200, 260, 320, 400, 500):
    o1, i1 = points(l193, Z193)
    K = np.array([[f,0,320],[0,f,180],[0,0,1]], float)
    ok, rvec, tvec = cv2.solvePnP(o1, i1, K, None, flags=cv2.SOLVEPNP_SQPNP)
    q0 = np.concatenate([rvec.ravel(), tvec.ravel(), [f, 0, 0, 80.0]])
    r = least_squares(residuals, q0)
    if best is None or r.cost < best.cost: best = r
q = best.x
res = residuals(q).reshape(-1,2)
R, _ = cv2.Rodrigues(q[0:3]); cam = -R.T @ q[3:6]
look = R.T @ np.array([0,0,1.0])
print("rms px %.2f  max px %.2f" % (np.sqrt((res**2).sum(1).mean()), np.sqrt((res**2).sum(1)).max()))
print("per point px:", np.round(np.sqrt((res**2).sum(1)), 1))
print("f %.0f px  -> horizontal FOV %.0f deg   k1 %.3f k2 %.3f" % (q[6], 2*np.degrees(np.arctan(320/q[6])), q[7], q[8]))
print("Z of the finished frame: %.1f mm (end G-code says 80)" % q[9])
print("camera at x %.0f y %.0f, %.0f mm above the nozzle plane" % (cam[0], cam[1], cam[2]))
print("looks along", np.round(look, 2))
np.save("q.npy", q)  # read by overlay.py
