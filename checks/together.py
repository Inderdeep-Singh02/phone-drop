# Things that happen while something else does: nothing a person sent may get lost, or be cut short in silence.
import common as c, json, os, pathlib, shutil, socket, subprocess, time
from common import check, pic, PHONE
O="application/octet-stream"; rows=lambda a: a.state()["waiting"]
def form(name,data,kind="text/plain"): return b"--B\r\nContent-Disposition: form-data; name=\"file\"; filename=\""+name.encode()+b"\"\r\nContent-Type: "+kind.encode()+b"\r\n\r\n"+data+b"\r\n--B--\r\n"
def begin(a,path,data,kind,half,addr=PHONE,more=""):  # sends half of it; the rest and the answer come when asked for
    s=socket.create_connection((addr,a.port)); s.settimeout(30); s.sendall(f"POST {path} HTTP/1.1\r\nHost: {'localhost' if addr!=PHONE else addr}:{a.port}\r\nContent-Type: {kind}\r\n{more}Content-Length: {len(data)}\r\nConnection: close\r\n\r\n".encode()+data[:half]); time.sleep(.5)
    def rest():
        s.sendall(data[half:]); r=b""
        while x:=s.recv(4000): r+=x
        s.close(); return int(r.split()[1]),r.split(b"\r\n\r\n",1)[1].decode()
    return rest
def restart(a,before=lambda: None):
    a.p.kill(); a.p.wait(); before(); a.p=subprocess.Popen(a.p.args)
    for _ in range(100):
        try: a.req("GET","/",addr=PHONE); return
        except OSError: time.sleep(.05)
a=c.App(8776,"--no-clipboard"); files=a.data/"files"
try:
    # a long text file is written to the disk while it arrives, and is still the whole text
    long=(b"All of this matters, down to the last line.\n"*220_000)[:9<<20]
    for what,name,body,kind in (("in a form","Text.txt",form("Text.txt",long),"multipart/form-data; boundary=B"),("by itself","",long,"text/plain"),("with a name of its own","log.txt",form("log.txt",long),"multipart/form-data; boundary=B")):
        r=a.phone("POST","send",body,{"Content-Type":kind}); i=a.items()[0]; there=files/(i.get("name") or "?"); check("9 MB of text "+what,r[0]==200 and i["kind"]=="file" and there.is_file() and there.read_bytes()==long and b"paste" not in r[1],(r[:2],str(i)[:200]))

    # another folder is chosen while a video arrives
    other=a.data/"other"; other.mkdir(); restart(a,lambda: (a.data/"folder.txt").write_text(str(other),"utf-8")); movie=os.urandom(30<<20); body=form("trip.mov",movie,"video/quicktime")
    rest=begin(a,f"/{a.key}/send",body,"multipart/form-data; boundary=B",15<<20); r=a.page("usual-folder"); s,said=rest(); there=other/"trip.mov"
    check("a video goes where it began to",r[0]==200 and s==200 and there.is_file() and there.read_bytes()==movie and said=="trip.mov is in the folder other.",(s,said,[x.name for x in files.iterdir()])); check("the next one goes to the new place",a.send("",("next.mov","video/quicktime",movie[:99]))[1]==b"next.mov is in Downloads." and (files/"next.mov").exists())
    check("and nothing is wrong",a.state()["folder"]["trouble"] is None,a.state()["folder"])

    # too large is about that file, not about the folder
    s=socket.create_connection((PHONE,a.port)); s.settimeout(10); s.sendall(f"POST /{a.key}/send HTTP/1.1\r\nHost: x\r\nContent-Type: video/quicktime\r\nContent-Length: {6<<30}\r\n\r\n".encode()); r=s.recv(4000); s.close()
    check("a file over 5 GB doesn't put the blame on the folder",b"larger than 5 GB" in r and a.state()["folder"]["trouble"] is None,(r[-60:],a.state()["folder"]["trouble"]))

    # the phone it is for is taken off the list while it is being added
    second=a.link(); phones=a.state()["phones"]; mine=next(p["id"] for p in phones if p["name"]=="iPhone 2"); a.page("send-to/"+mine); body=os.urandom(3<<20)
    rest=begin(a,"/api/send/file/slides.pdf",body,O,1<<20,"127.0.0.1","X-Phone-Drop: 1\r\n"); a.page("unlink/"+mine); r=rest(); check("it is for any phone then",r==(200,"ok") and [x["name"] for x in json.loads(a.phone("GET","box")[1])]==["slides.pdf"],(r,rows(a)))
    a.link(); ids=[p["id"] for p in a.state()["phones"]]; a.page("send-to/"+ids[0]); rest=begin(a,"/api/send/file/first.pdf",body,O,1<<20,"127.0.0.1","X-Phone-Drop: 1\r\n"); a.page("send-to/"+ids[1]); r=rest(); check("choosing another one is for the next thing",rows(a)[0]["name"]=="first.pdf" and rows(a)[0]["to"]==ids[0],(r,rows(a)[0])); a.page("send-to/any"); [a.page("unsend/"+x["id"]) for x in rows(a)]

    # an hour is over while the phone gets everything at once
    big=os.urandom(60<<20); a.page("send/file/big.bin",big); a.page("send/file/last.bin",b"last"); shutil.copytree(a.data/"waiting",a.data/"kept"); old=[{**x,"at":time.time()-3600+6} for x in rows(a)]
    def nearly(): shutil.rmtree(a.data/"waiting"); shutil.move(a.data/"kept",a.data/"waiting"); (a.data/"waiting"/"list.json").write_text(json.dumps(old),"utf-8")
    restart(a,nearly); s=socket.create_connection((PHONE,a.port)); s.settimeout(30); s.sendall(f"GET /{a.key}/all/all.zip HTTP/1.1\r\nHost: x\r\nConnection: close\r\n\r\n".encode()); got=s.recv(1000); end=time.time()+8
    while time.time()<end: a.phone("GET","box"); time.sleep(.5)
    while True:
        try: x=s.recv(1<<20)
        except OSError: break
        if not x: break
        got+=x
    s.close(); head,data=got.split(b"\r\n\r\n",1); size=int(head.lower().split(b"content-length: ")[1].split()[0]); check("everything arrives",len(data)==size and big in data and b"last" in data,(len(data),size)); time.sleep(.3); check("and then it is over",rows(a)==[] and list((a.data/"waiting").iterdir())==[],rows(a))

    # Windows' own disk is full, or not to be written to, but the chosen one is fine
    import tempfile; h=pathlib.Path(tempfile.mkdtemp(prefix="phonedrop_")); (h/"a.png").write_bytes(pic("PNG")); subprocess.run(["powershell","-NoProfile","-ExecutionPolicy","Bypass","-File",str(pathlib.Path(__file__).parent/"make_heic.ps1"),str(h/"a.png"),str(h/"a.heic")],capture_output=True); heic=(h/"a.heic").read_bytes(); shutil.rmtree(h,ignore_errors=True)
    shutil.rmtree(a.data/"tmp"); r=a.send("IMG_1",("IMG_1.HEIC","image/heic",heic)); check("a photo that can't become a JPG stays as it is",r[0]==200 and (files/"IMG_1.heic").exists() and (files/"IMG_1.heic").read_bytes()==heic,(r[:2],[x.name for x in files.iterdir()]))
finally: a.stop()
c.done("together")
