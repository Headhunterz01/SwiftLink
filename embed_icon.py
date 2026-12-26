"""Run with Python on Windows after cargo build, passing the compiled EXE path."""
import ctypes as c,struct,sys
from pathlib import Path
k=c.WinDLL("kernel32",use_last_error=True)
P=c.c_void_p
begin=k.BeginUpdateResourceW
begin.argtypes=[c.c_wchar_p,c.c_int]
begin.restype=P
update=k.UpdateResourceW
update.argtypes=[P,P,P,c.c_ushort,P,c.c_uint]
end=k.EndUpdateResourceW
end.argtypes=[P,c.c_int]
ico=Path(__file__).with_name('icon.ico').read_bytes()
group=ico[:6]
handle=begin(sys.argv[1],0)
if not handle:raise c.WinError(c.get_last_error())
try:
    for i in range(struct.unpack_from('<H',ico,4)[0]):
        off=6+16*i
        n,pos=struct.unpack_from('<II',ico,off+8)
        group+=ico[off:off+12]+struct.pack('<H',i+1)
        if not update(handle,3,i+1,0,ico[pos:pos+n],n):raise c.WinError(c.get_last_error())
    if not update(handle,14,101,0,group,len(group)):raise c.WinError(c.get_last_error())
except:
    end(handle,1)
    raise
if not end(handle,0):raise c.WinError(c.get_last_error())
