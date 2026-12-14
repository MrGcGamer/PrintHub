# Outer walls of the nine calibration pegs, 0.2 mm layers, as OrcaSlicer marks them.
import sys
C=[38.0,128.0,218.0]
H={(c,r):10+12*r+4*c for c in range(3) for r in range(3)}
out=["; filament_colour = #FF5A1F","G90","M83",";TYPE:Custom","G1 X20 Y5 Z0.2 F9000","G1 X120 Y5 E5"]
for layer in range(1, 211):
    z=round(layer*0.2,2)
    out += [";LAYER_CHANGE", f";Z:{z}", ";TYPE:Outer wall"]
    for (c,r),h in H.items():
        if z > h: continue
        x0,y0=C[c]-5,C[r]-5
        out += [f"G0 X{x0} Y{y0} Z{z}", f"G1 X{x0+10} Y{y0} E0.4", f"G1 X{x0+10} Y{y0+10} E0.4", f"G1 X{x0} Y{y0+10} E0.4", f"G1 X{x0} Y{y0} E0.4"]
open(sys.argv[1],"w").write("\n".join(out)+"\n")
