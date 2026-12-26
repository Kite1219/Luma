import ctypes as c
from ctypes import wintypes as w
u=c.windll.user32
u.SetProcessDPIAware()
def cls(h):
 b=c.create_unicode_buffer(128)
 u.GetClassNameW(h,b,128)
 return b.value
def info(h):
 r=w.RECT()
 u.GetWindowRect(h,c.byref(r))
 print(h,cls(h),hex(u.GetWindowLongW(h,-20)&0xffffffff),r.left,r.top,r.right,r.bottom,u.IsWindowVisible(h))
def children(h):
 a=u.GetWindow(h,5)
 while a:
  yield a
  a=u.GetWindow(a,2)
if __name__=='__main__':
 for h in children(u.GetDesktopWindow()):
  if cls(h) in ('Progman','WorkerW','LumaTray'):
   info(h)
   for child in children(h):
    info(child)
    for g in children(child):
     if cls(g)=='LumaCanvas': info(g)
