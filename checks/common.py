# Shared by the other scripts here, which test the finished program. Each starts copies of its own, on
# other ports and with their own folders, so a Phone Drop that is in use isn't touched.
import http.client, io, json, subprocess, sys, time, pathlib, os, shutil, tempfile
from scan import scan
EXE = os.environ.get("PHONE_DROP") or str(pathlib.Path(__file__).resolve().parents[1]/"target"/"release"/"PhoneDrop.exe")
SHIFT = int(os.environ.get("PHONE_DROP_PORTS", 0))  # added to every port, so that two sets of checks can run at once
PHONE = "127.0.0.2"  # a pretend network, so nothing is opened on the real one
class App:
    def __init__(s, port, *flags, approved=True):
        port+=SHIFT; s.port=port; s.data=pathlib.Path(tempfile.mkdtemp(prefix="phonedrop_"))
        if approved: (s.data/"networks.json").write_text('{"test": "Test network"}')
        s.p=subprocess.Popen([EXE,"--tray","--port",str(port),"--data",str(s.data),"--save-to",str(s.data/"files"),"--pretend-network",PHONE,*flags])
        for _ in range(100):
            try:
                s.req("GET","/")
                if approved: s.req("GET","/",addr=PHONE)
                break
            except OSError:
                if s.p.poll() is not None: raise SystemExit(f"it ended right away ({s.p.returncode})")
                time.sleep(.05)
        else: raise SystemExit("server did not start")
        s.key=s.link() if approved else None
    def code(s): return scan(s.req("GET","/code.svg")[1].decode()).split("/")[3]  # what the camera sees
    def link(s,agent="Mozilla/5.0 (iPhone; CPU iPhone OS 18_7 like Mac OS X)"):  # scan it, and follow to the phone's own address
        r=s.req("GET",f"/{s.code()}/",h={"User-Agent":agent},addr=PHONE); assert r[0]==303,r[:2]; return r[2]["Location"].strip("/")
    def req(s,m,path,body=None,h={},host=None,addr="127.0.0.1"):
        c=http.client.HTTPConnection(addr,s.port,timeout=60); c.request(m,path,body,{"Host":f"{host or ('localhost' if addr=='127.0.0.1' else addr)}:{s.port}",**h}); r=c.getresponse(); return r.status,r.read(),r.headers
    def phone(s,m,path,body=None,h={},key=None): return s.req(m,f"/{key or s.key}/{path}",body,h,addr=PHONE)
    def page(s,path,body=None,h={}): return s.req("POST","/api/"+path,body,{"X-Phone-Drop":"1",**h})
    def send(s,text=None,file=None,key=None):
        b="XBOUNDX"; out=b""
        if text is not None: out+=f'--{b}\r\nContent-Disposition: form-data; name="text"\r\n\r\n'.encode()+text.encode()+b"\r\n"
        if file: out+=f'--{b}\r\nContent-Disposition: form-data; name="file"; filename="{file[0]}"\r\nContent-Type: {file[1]}\r\n\r\n'.encode()+file[2]+b"\r\n"
        out+=f"--{b}--\r\n".encode()
        return s.phone("POST","send",out,{"Content-Type":f"multipart/form-data; boundary={b}"},key=key)
    def state(s): return json.loads(s.req("GET","/api/state")[1])
    def items(s): return s.state()["items"]
    def stop(s,tidy=True):
        s.p.kill(); s.p.wait()
        if tidy: shutil.rmtree(s.data,ignore_errors=True)
fails=0; passed=0
def downloads(): return sorted((e.name,e.stat().st_mtime,e.stat().st_size) for e in os.scandir(pathlib.Path.home()/'Downloads'))
def check(name,ok,info=""):
    global fails,passed; fails+=not ok; passed+=bool(ok)
    if not ok: print("FAIL "+name,str(info)[:600])
def done(name): print(f"{name}: {passed} passed, {fails} failed")
def pic(fmt,size=(400,300)):
    from PIL import Image; i=Image.new("RGB",size,(200,30,30)); i.paste((30,30,200),(size[0]//2,0,*size)); b=io.BytesIO(); i.save(b,fmt); return b.getvalue()
def movie(size=0,codec="avc1",sound=None):  # an MP4 with nothing to see, as large as it has to be
    box=lambda name,*parts: (8+sum(map(len,parts))).to_bytes(4,"big")+name.encode()+b"".join(parts)
    track=lambda kind,codec: box("trak",box("mdia",box("hdlr",bytes(8),kind.encode(),bytes(12)),box("minf",box("stbl",box("stsd",bytes(7),b"\1",box(codec,bytes(20)))))))
    return box("ftyp",b"isom",bytes(4))+box("mdat",os.urandom(size))+box("moov",track("vide",codec),*([track("soun",sound)] if sound else []))
