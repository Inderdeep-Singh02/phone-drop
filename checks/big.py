import common as c, http.client, os, time, hashlib
from common import check
a=c.App(8794,"--no-clipboard")
def mem():
    o=c.subprocess.run(["powershell","-NoProfile","-Command",f"$p=Get-Process -Id {a.p.pid}; $p.PeakPagedMemorySize64; $p.PeakWorkingSet64; $p.CPU"],capture_output=True,text=True).stdout.split(); return int(o[0])/2**20,int(o[1])/2**20,float(o[2])
try:
    b0=mem(); block=b"\0\0\0\x14ftypqt  "+os.urandom(2**20-12); N=400; pre=b'--B\r\nContent-Disposition: form-data; name="file"; filename="IMG_7.MOV"\r\nContent-Type: video/quicktime\r\n\r\n'; post=b"\r\n--B--\r\n"
    want=hashlib.sha256()
    def body():
        yield pre
        for _ in range(N): want.update(block); yield block
        yield post
    t=time.time(); h=http.client.HTTPConnection(c.PHONE,a.port,timeout=90); h.request("POST",f"/{a.key}/send",body(),{"Content-Type":"multipart/form-data; boundary=B","Content-Length":str(len(pre)+N*2**20+len(post))}); r=h.getresponse(); m=r.read(); dt=time.time()-t
    f=a.data/"files"/"IMG_7.MOV"; got=hashlib.sha256()
    with open(f,"rb") as g:
        while x:=g.read(2**22): got.update(x)
    check(f"400 MB video identical ({dt:.1f}s)",r.status==200 and got.digest()==want.digest(),(r.status,m)); b1=mem()
    print(f"private memory peak {b0[0]:.0f} -> {b1[0]:.0f} MB, working set peak {b0[1]:.0f} -> {b1[1]:.0f} MB, processor {b1[2]-b0[2]:.1f}s"); check("memory stays small",b1[0]-b0[0]<100); check("no temporary files left",not list((a.data/"tmp").iterdir())); f.unlink()
finally: a.stop()
c.done("big")
