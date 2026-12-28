import common as c, socket, re, time, pathlib
import json
from common import check, pic, PHONE
real=c.downloads(); a=c.App(8799,"--no-clipboard"); files=a.data/"files"; tmp=a.data/"tmp"
try:
    st,b,_=a.send("héllo 👋\nline two",("Text.txt","text/plain","héllo 👋\nline two".encode())); i=a.items()[0]
    check("plain text",st==200 and i["kind"]=="text" and i["text"]=="héllo 👋\nline two",(st,b,i))
    j=pic("JPEG"); st,b,_=a.send("IMG_1",("IMG_1.JPG","image/jpeg",j)); i=a.items()[0]
    check("jpg bytes identical",i["kind"]=="image" and a.req("GET","/file/"+i["id"])[1]==j and b==b"IMG_1.JPG is in Downloads.",(i,b))
    a.send("IMG_1",("IMG_1.JPG","image/jpeg",j)); check("same name kept apart",a.items()[0]["name"]=="IMG_1 (2).JPG",a.items()[0])
    p=pic("PNG"); a.send("",("shot.heic","image/heic",p)); check("wrong extension fixed",a.items()[0]["name"]=="shot.png",a.items()[0])
    tricky=b"%PDF\r\n--XBOUND\r\n\r\n\x00\xff"; a.send("doc",("d.pdf","application/pdf",tricky)); i=a.items()[0]
    check("pdf intact on disk",i["kind"]=="file" and (files/"d.pdf").read_bytes()==tricky,i); check("pdf not served to the browser",a.req("GET","/file/"+i["id"])[0]==404)
    a.send("x",("..\\..\\evil.html","text/html",b"<script>")); i=a.items()[0]; check("path escape blocked",(files/i["name"]).exists() and "\\" not in i["name"],i)
    mark=lambda n: pathlib.Path(f"{files/n}:Zone.Identifier").exists(); check("web page and pdf are marked as coming from elsewhere, photos not",mark(i["name"]) and mark("d.pdf") and not mark("IMG_1.JPG") and "ZoneId=3" in pathlib.Path(f"{files/'d.pdf'}:Zone.Identifier").read_text())
    st,b,_=a.phone("POST","send",p,{"Content-Type":"image/png"}); check("raw body image",st==200 and a.items()[0]["kind"]=="image",(st,b))
    st,b,_=a.phone("POST","send",(p[k:k+100] for k in range(0,len(p),100)),{"Content-Type":"image/png"}); check("chunked upload",st==200,(st,b))
    n=len(a.items()); t=time.time()
    check("wrong key refused",a.send("x",key="nope")[0]==403 and time.time()-t>=1); check("almost right key refused",a.send("x",key=a.key[:-1])[0]==403 and a.send("x",key=a.key+"a")[0]==403)
    check("empty refused",a.send("")[0]==400); check("refused items not stored",len(a.items())==n)
    # what another device can and can't see
    r=a.req("GET","/",addr=PHONE); check("front door shows no key",r[0]==200 and a.key.encode() not in r[1])
    r=a.req("GET","/icon.png"); check("the page has its icon",r[0]==200 and r[1].startswith(b"\x89PNG") and r[2]["Content-Type"]=="image/png",r[0])
    for path in ("/icon.png","/api/state","/code.svg","/file/"+i["id"],"/api/items",f"/{a.key}/api/state",f"/{a.key}/file/{i['id']}"):
        for host in (None,"localhost"): r=a.req("GET",path,addr=PHONE,host=host); check("phone side has no "+path,r[0] in(403,404) and a.key.encode() not in r[1],r[:2])
    check("phone side can't approve or unlink",all(a.req("POST","/api/"+x,h={"X-Phone-Drop":"1"},addr=PHONE)[0] in(403,404) for x in("approve/test","unlink/"+a.state()["phones"][0]["id"])) and len(a.state()["phones"])==1)
    r=a.req("POST","/send/abcdefghjk",b"x",addr=PHONE); check("a Shortcut with an old address says what to do",r[0]==404 and b"scan its code to get a new one" in r[1],r[:2])
    check("foreign host name blocked",a.req("GET","/api/state",host="evil.com")[0]==403 and a.req("GET","/code.svg",host="evil.com")[0]==403)
    i=a.items()[0]; check("other sites cannot post",a.req("POST","/api/remove/"+i["id"])[0]==403 and a.req("POST","/api/send/text","x")[0]==403)
    r=a.req("GET","/api/state"); check("no permission for other sites",r[2].get("Access-Control-Allow-Origin") is None and r[2]["X-Frame-Options"]=="DENY" and r[2]["Cache-Control"]=="no-store")
    i=[x for x in a.items() if x.get("name")=="d.pdf"][0]; n=len(a.items()); a.page("remove/"+i["id"]); check("remove keeps the file",(files/"d.pdf").exists() and len(a.items())==n-1)
    b=b"--B\r\nContent-Disposition: form-data; name=\"text\"\r\n\r\nhi\r\n--B\r\nContent-Disposition: form-data; name=\"file\"; filename=\"v.mov\"\r\n\r\nhalf"; n=len(a.items())
    st,m,_=a.phone("POST","send",b,{"Content-Type":"multipart/form-data; boundary=B"}); check("cut-off form refused",st==400 and b"cut off" in m,(st,m))
    s=socket.create_connection((PHONE,a.port)); s.sendall(f"POST /{a.key}/send HTTP/1.1\r\nHost: x\r\nContent-Type: video/quicktime\r\nContent-Length: 5000\r\n\r\nabc".encode()); s.shutdown(socket.SHUT_WR); s.settimeout(5); m=s.recv(500); s.close(); check("dropped connection not kept",b" 200 " not in m and len(a.items())==n,m)
    s=socket.create_connection((PHONE,a.port)); s.sendall(f"POST /{a.key}/send HTTP/1.1\r\nHost: x\r\nContent-Length: {6*1024**3}\r\n\r\n".encode()); s.settimeout(5); m=s.recv(2000); s.close(); check("over 5 GB refused",b"larger than 5 GB" in m,m)
    time.sleep(.3); check("no temporary files left",not list(tmp.iterdir()),list(tmp.iterdir()))
    i=[x for x in a.items() if x.get("name")=="shot.png"][0]; (files/"shot.png").unlink(); j=[x for x in a.items() if x["id"]==i["id"]][0]; r=a.page("copy/"+i["id"]); check("moved file is marked, copy explains",j["missing"] and r[0]==500 and b"moved or deleted" in r[1],(j,r[:2]))
    check("log has no content or key",not re.search("line two|"+a.key,(a.data/"log.txt").read_text()),(a.data/"log.txt").read_text())
    # networks and the key
    old=a.key; hung=socket.create_connection((PHONE,a.port)); a.page("disapprove/test"); time.sleep(.3)
    try: a.req("GET","/",addr=PHONE); check("approval taken back: nothing listens",False)
    except OSError: check("",True)
    hung.settimeout(3)
    try: hung.sendall(f"GET /{old}/waiting HTTP/1.1\r\nHost: x\r\n\r\n".encode()); m=hung.recv(100)
    except OSError: m=b""
    check("open connection was cut",m==b"",m); check("approve again",a.page("approve/test")[0]==200 and a.phone("GET","waiting")[0]==200); check("unknown network can't be approved",a.page("approve/other")[0]==409)
    seen=a.state()["code"]; code=a.code(); get=lambda k,p="": a.phone("GET",p,key=k); check("the code stays while it is shown",a.code()==code and a.state()["code"]==seen)
    check("the code only links, it can't send or collect",a.send("x",key=code)[0]==403 and get(code,"collect")[0]==403 and get(code,"box")[0]==403 and len(a.state()["phones"])==1)
    new=a.link("Mozilla/5.0 (Linux; Android 16)"); r=get(code); check("a second phone gets its own key",new not in(old,code) and get(new,"box")[0]==200 and [p["name"] for p in a.state()["phones"]]==["iPhone","Android"],a.state()["phones"])
    check("asking again right away gets the same one",r[0]==303 and r[2]["Location"]==f"/{new}/" and len(a.state()["phones"])==2,r); check("the page shows a new code",a.state()["code"]!=seen and a.code()!=code)
    check("keys stay out of the page's list",not re.search(f"{old}|{new}|{a.code()}",json.dumps(a.state()))); first=a.state()["phones"][0]["id"]; a.page("unlink/"+first)
    check("a removed phone is out, the other stays",get(old)[0]==403 and a.send("x",key=old)[0]==403 and get(new)[0]==200 and len(a.state()["phones"])==1); check("log has no key",not re.search(f"{old}|{new}|{code}",(a.data/"log.txt").read_text()))
    b=c.App(8795,"--no-clipboard",approved=False)
    try:
        time.sleep(.5)
        try: b.req("GET","/",addr=PHONE); check("not approved: nothing listens",False)
        except OSError: check("",True)
        check("every real network is off too",all(not n["approved"] for n in b.state()["networks"]))
        ls=c.subprocess.run(["netstat","-ano","-p","tcp"],capture_output=True,text=True).stdout; ls=[l.split()[1] for l in ls.splitlines() if l.strip().endswith(str(b.p.pid)) and "LISTENING" in l]; check("listens on this computer only",ls==[f"127.0.0.1:{b.port}"],ls)
    finally: b.stop()
    s=socket.socket(); s.bind(("127.0.0.1",8790+c.SHIFT)); s.listen(); r=c.subprocess.run([c.EXE,"--tray","--port",str(8790+c.SHIFT),"--data",str(a.data/"x"),"--save-to",str(a.data/"y")],timeout=20); check("says so if the port is taken",r.returncode==1 and f"using port {8790+c.SHIFT}" in (a.data/"x"/"log.txt").read_text())
    check("real Downloads untouched",c.downloads()==real)
finally: a.stop()
c.done("network and security")
