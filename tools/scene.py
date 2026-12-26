"""Build the original Moonrise sample with Python, NumPy, Pillow and FFmpeg."""
import numpy as np, subprocess as sp
from PIL import Image, ImageDraw
from pathlib import Path
import os
os.chdir(Path(__file__).resolve().parent.parent)
rng=np.random.default_rng(21)
W,H=1920,1080
y,x=np.mgrid[:H,:W].astype('f')/2
def gradient(stops,colors):
 return np.stack([np.interp(y,stops,c) for c in zip(*colors)],2)
sky=gradient([0,130,240,323],[ (5,10,32),(19,38,79),(119,95,149),(255,158,114)])
d=np.hypot(x-643,y-210)
sky+=np.exp(-d[:,:,None]/70)*[104,65,30]
sky[d<52]=[255,237,199]
stars=[(rng.integers(W),rng.integers(410),rng.random()*6.28) for _ in range(190)]
terrain=Image.new('RGBA',(W,H))
pen=ImageDraw.Draw(terrain)
for i,col in enumerate(['#986880','#664e76','#413961','#23294a','#101832']):
 edge=np.interp(x[0],[0,130,240,350,455,510,620,700,840,960],
 [170,194,220,205,260,242,282,247,178,156])
 edge=323-(323-edge)*(1-i*.17)+i*3
 for k in [95,41,16,6,2]:
  edge+=np.interp(x[0],np.arange(0,W/2,k),rng.normal(0,k**.68,len(range(0,W//2,k))))
 edge=np.minimum(edge,326)
 for j,z in enumerate(edge):
  z*=2
  pen.line((j,z,j,659),fill=col)
  if i>=3 and rng.random()<.33:
   h=rng.uniform(2,12)*(1+abs(j-550)/290)
   pen.polygon([(j-h*.18,z+3),(j,z-h),(j+h*.18,z+3)],fill=col)
mask=np.array(terrain)
sky[mask[:,:,3]>0]=mask[mask[:,:,3]>0,:3]
lake=y[660:]-330
xx=x[660:]
noise=rng.normal(0,1,H-660)[:,None]
proc=sp.Popen(['tools/ffmpeg.exe','-loglevel','error','-y','-f','rawvideo','-pix_fmt','rgb24','-s','1920x1080','-r','15','-i','-','-vf','untile=1x3','-q:v','3','-pix_fmt','yuvj420p','-f','mjpeg','target/Strips.mjpg'],stdin=sp.PIPE)
for t in np.arange(120)*2*np.pi/120:
 a=sky.copy()
 for j,k,f in stars:
  a[k,j]+=105+85*np.sin(t+f)
 for i in range(3):
  p=(x*.005+i*2+t)
  line=85+i*23+32*np.sin(x*.006+t+i*.34)+18*np.cos(x*.009-t)
  glow=np.exp(-((y-line)/49)**2)*(.5+.5*np.sin(p))**2
  a+=glow[:,:,None]*[0,27,25]
 wave=np.sin(lake*.44+xx*.024+noise+t*2)+np.sin(xx*.011-lake*.18+noise-t*3)
 sx=np.clip(2*(xx+wave*(3+lake*.08)),0,W-1).astype(int)
 sy=np.clip(2*(328-lake*.85+wave*(2+lake*.11)),0,656).astype(int)
 a[660:]=a[sy,sx]*(.68-lake[:,:,None]*.0023)+[1,7,17]
 glint=np.exp(-((sx/2-643)/(11+lake*.24))**2)*np.maximum(0,wave-.66)
 a[660:]+=glint[:,:,None]*[180,123,56]
 for i in range(42):
  j=int(480+420*np.sin(i*15)+10*np.cos(t+i))
  k=int(350+155*np.sin(i*13)**2+6*np.sin(t+i))
  a[k*2:k*2+3,j*2:j*2+3]+=np.array([215,161,92])*(.5+.5*np.cos(i+t))
 frame=a.clip(0,255).astype('uint8')
 if not t: Image.fromarray(frame).save('target/preview.png')
 proc.stdin.write(frame.tobytes())
proc.stdin.close()
assert proc.wait()==0

