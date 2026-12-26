from wincheck import *
import time,psutil,sys,statistics as st
tray=u.FindWindowW("LumaTray",None)
assert tray
pid=w.DWORD()
u.GetWindowThreadProcessId(tray,c.byref(pid))
app=psutil.Process(pid.value)
def command(n):
 u.PostMessageW(tray,273,n,0)
 time.sleep(.7)
def sample(seconds):
 writes=app.io_counters().write_bytes
 app.cpu_percent()
 mem=[]
 reads=[]
 frames=lambda:u.SendMessageW(tray,0x8003,0,0)
 before=frames()
 start=time.perf_counter()
 for i in range(seconds*5):
  m=app.memory_full_info()
  mem.append((m.uss,m.rss,m.private))
  reads.append(app.io_counters().read_bytes)
  time.sleep(.2)
 cpu=app.cpu_percent()/psutil.cpu_count()
 print("bytes written",app.io_counters().write_bytes-writes,"fps",round((frames()-before)/(time.perf_counter()-start),2),"seconds",round(time.perf_counter()-start,2),"private resident / total resident / commit MiB (max)",[round(max(vals)/2**20,2) for vals in zip(*mem)],"CPU %",round(cpu,3),"read MB",round((reads[-1]-reads[0])/1e6,2),flush=True)
for arg in sys.argv[1:]:
 if arg.startswith("c"):command(int(arg[1:]))
 else:sample(int(arg))
