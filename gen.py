import struct,os,sys
u16=lambda x:struct.pack('<H',x); u32=lambda x:struct.pack('<I',x)
def li(t):
    v=u32(0x11)+u32(3)+u32(0)+u32(0x10)+b'\0'; a=t.encode('ascii')+b'\0'; w=t.encode('utf-16le')+b'\0\0'
    va=0x24; ba=va+len(v); sa=ba+len(a); bu=sa+1; su=bu+len(w); n=su+2
    return u32(n)+u32(0x24)+u32(1)+u32(va)+u32(ba)+u32(0)+u32(sa)+u32(bu)+u32(su)+v+a+b'\0'+w+u16(0)
def sd(s): return u16(len(s))+s.encode('utf-16le')
def ps(i):
    w=i.encode('utf-16le')+b'\0\0'; val=u16(0x1f)+u16(0)+u32(len(w)//2)+w
    while len(val)%4: val+=b'\0'
    p=u32(9+len(val))+u32(5)+b'\0'+val
    f=bytes([0x55,0x28,0x4C,0x9F,0x79,0x9F,0x39,0x4B,0xA8,0xD0,0xE1,0xD4,0x2D,0xE1,0xD5,0xF3])
    st=u32(28+len(p))+u32(0x53505331)+f+p+u32(0)
    return u32(12+len(st))+u32(0xA0000009)+st+u32(0)
def env(t): return u32(0x314)+u32(0xA0000001)+t.encode('ascii').ljust(260,b'\0')+t.encode('utf-16le').ljust(520,b'\0')
def lnk(t,d,info=True,e=False,store=True):
    f=4|0x10|0x40|0x80|(2 if info else 0)|(0x200 if e else 0)
    b=u32(0x4c)+bytes([1,0x14,2,0,0,0,0,0,0xC0,0,0,0,0,0,0,0x46])+u32(f)+u32(0x20)+b'\0'*24+u32(0)+u32(0)+u32(1)+u16(0)+u16(0)+u32(0)+u32(0)
    if info: b+=li(t)
    b+=sd('BIcraft')+sd(d)+sd(t)
    if e: b+=env(t)
    if store: b+=ps('BIcraft.Desktop')
    return b+u32(0)
r=sys.argv[1]
for n,k in {'now':{},'now-nostore':dict(store=False),'env':dict(e=True),'env-only':dict(info=False,e=True)}.items():
    d=os.path.join(r,n); os.makedirs(d); t=os.path.join(d,'mark.cmd')
    open(t,'w').write('@echo off\r\necho started> "%~dp0started.txt"\r\n')
    open(os.path.join(d,'x.lnk'),'wb').write(lnk(t,d,**k))
