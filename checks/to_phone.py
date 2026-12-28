import common as c, json, os, time, socket, http.client, urllib.parse
from common import check, pic, PHONE
a=c.App(8796,"--no-clipboard"); wait=lambda: json.loads(a.phone("GET","collect")[1]); asks=lambda: json.loads(a.phone("GET","waiting")[1]); rows=lambda: a.state()["waiting"]
def fetch(url): u=urllib.parse.urlsplit(url); assert u.netloc==f"{PHONE}:{a.port}",url; return a.req("GET",u.path,addr=PHONE)
try:
    w=wait(); check("nothing waiting",w=={"photos":[],"files":[],"message":"Nothing is waiting on the laptop."} and set(asks())=={"laptop","address","pick","gets","shots"} and asks()["gets"]=={"Get it":"yes"} and asks()["shots"]=={"Send the screenshot":"yes"} and asks()["pick"]=="Send what I copied",(w,asks()))
    check("empty text refused",a.page("send/text","  \n")[0]==400)
    a.page("send/text","héllo 👋\nline two".encode()); jpg=pic("JPEG"); pdf=os.urandom(700_001); mov=os.urandom(5_000_000)
    for n,d in (("My photo #1.jpg",jpg),("clip.MOV",mov),("हिंदी नोट & 100%.pdf",pdf),("..\\..\\up.txt",b"plain")): r=a.page("send/file/"+urllib.parse.quote(n,safe=""),d); check("added "+n,r[0]==200,r[:2])
    check("page shows them",[x["name"] for x in rows()][::-1]==["héllo 👋\nline two","My photo #1.jpg","clip.MOV","हिंदी नोट & 100%.pdf","_.._up.txt"],rows()); check("they are not in the inbox or Downloads",a.items()==[] and not list((a.data/"files").iterdir()))
    check("asks about what is waiting",asks()["question"]=="_.._up.txt and 4 more are waiting on the laptop." and asks()["choices"]==["Get it","Send what I copied"],asks())
    w=wait(); check("text comes with the list",w["text"]=="héllo 👋\nline two"); check("sorted for the phone",len(w["photos"])==2 and len(w["files"])==2,w); check("message",w["message"]=="The text is ready to paste. Added 2 items to Photos. Saved 2 files in the Phone Drop folder in Files.",w["message"])
    time.sleep(.2); check("text is collected once","text" not in wait())
    r=fetch(w["photos"][0]); check("photo identical",r[1]==jpg and r[2]["Content-Type"]=="image/jpeg" and urllib.parse.unquote(w["photos"][0].split("/")[-1])=="My photo #1.jpg",r[2])
    r=fetch(w["files"][0]["address"]); check("file identical, name kept",r[1]==pdf and w["files"][0]["name"]=="हिंदी नोट & 100%.pdf" and urllib.parse.unquote(r[2]["Content-Disposition"].split("''")[1])=="हिंदी नोट & 100%.pdf",r[2])
    # a phone that walks away halfway
    s=socket.create_connection((PHONE,a.port)); s.setsockopt(socket.SOL_SOCKET,socket.SO_RCVBUF,4096); s.sendall(f"GET {urllib.parse.urlsplit(w['photos'][1]).path} HTTP/1.1\r\nHost: x\r\n\r\n".encode()); s.recv(1000); s.close(); time.sleep(.5)
    check("half a download still waits",len(wait()["photos"])==1,rows()); r=fetch(w["photos"][1]); check("video identical the second time",r[1]==mov and r[2]["Content-Type"]=="video/quicktime")
    time.sleep(.2); check("collected things are gone for the phone",fetch(w["photos"][0])[0]==404 and wait()["photos"]==[]); done=[x for x in rows() if x["collected"]]; check("page says collected",len(done)==4,rows())
    i=[x for x in rows() if x["name"]=="clip.MOV"][0]; a.page("send-again/"+i["id"]); check("send again",fetch(wait()["photos"][0])[1]==mov)
    left=[x for x in rows() if x["name"]=="_.._up.txt"][0]; url=wait()["files"][0]["address"]; a.page("unsend/"+left["id"]); check("remove really removes",fetch(url)[0]==404 and not (a.data/"waiting"/left["id"]).exists() and wait()["files"]==[])
    check("made-up ids refused",a.phone("GET","waiting/..%2F..%2Fkey.txt/x")[0]==404 and a.phone("GET","waiting/nope/x")[0]==404)
    for path in ("get","box","waiting","waiting?now=1&screenshot=1","collect","Phone%20Drop.shortcut","waiting/"+i["id"]+"/clip.MOV",""): check("needs the key: "+path,a.phone("GET",path,key="wrong")[0]==403)
    # the page on the phone
    box=lambda: json.loads(a.phone("GET","box")[1]); a.page("send/text","for the page".encode()); a.page("send/file/look.jpg",jpg); a.page("send/file/doc.pdf",pdf)
    b=box(); check("page lists what is waiting",[(x["kind"],x["name"],x["picture"]) for x in b[:3]]==[("file","doc.pdf",False),("photo","look.jpg",True),("text","for the page",False)] and "path" not in b[0],b)
    r=a.phone("GET",f"waiting/{b[1]['id']}/look.jpg?look"); time.sleep(.2); check("looking at a photo isn't collecting it",r[1]==jpg and len(box())==len(b)); a.phone("POST",f"done/{b[1]['id']}"); a.phone("POST",f"done/{b[2]['id']}"); r=a.phone("GET",f"waiting/{b[0]['id']}/doc.pdf"); time.sleep(.2); check("done, copied and downloaded things leave the page",r[1]==pdf and len(box())==len(b)-3,box())
    check("done needs the key",a.phone("POST",f"done/{b[0]['id']}",key="wrong")[0]==403)
    r=a.phone("GET",""); t=r[1].decode(); link=t.split('href="shortcuts://')[1].split('"')[0].replace("&amp;","&"); q=urllib.parse.parse_qs(urllib.parse.urlsplit("shortcuts://"+link).query)
    check("setup page links this address",q=={"name":["Phone Drop"],"input":["text"],"text":[f"phonedrop:http://{PHONE}:{a.port}/{a.key}/"]},q); check("setup page is filled in","{{" not in t)
    s=a.phone("GET","Phone%20Drop.shortcut"); check("the signed Shortcut is there to add",f'id="add" href="{(c.pathlib.Path(__file__).resolve().parents[1]/"shortcuts"/"link.txt").read_text().strip() or "Phone%20Drop.shortcut"}"' in t and s[0]==200 and s[1][:4]==b"AEA1" and s[1]==(c.pathlib.Path(__file__).resolve().parents[1]/"shortcuts"/"Phone Drop.shortcut").read_bytes() and "Phone Drop.shortcut" in s[2]["Content-Disposition"],(s[0],len(s[1])))
    r=a.req("GET","/code.svg"); check("code for the camera",r[0]==200 and r[1].startswith(b"<svg")); check("page has the address for a Shortcut of one's own",f"'http://{PHONE}:{a.port}/{a.key}/'" in t)
    # From Laptop, made by hand: one list for everything, text apart
    [a.page("unsend/"+x["id"]) for x in rows()]; a.page("send/text",b"words"); a.page("send/file/p.jpg",jpg); a.page("send/file/d.pdf",pdf); w=json.loads(a.phone("GET","get")[1])
    check("a Shortcut of one's own gets it all",w["text"]=="words" and [fetch(x)[1] for x in w["files"]]==[jpg,pdf] and w["message"]=="The text is ready to paste. Saved 2 files.",w); time.sleep(.2); w=json.loads(a.phone("GET","get")[1]); check("and only once","text" not in w and w["files"]==[],w)
    n=a.data; a.page("send/file/last.zip",b"zip"); a.stop(tidy=False); check("left over",len(list((n/"waiting").iterdir()))>0); a.p=c.subprocess.Popen([c.EXE,"--tray","--port",str(a.port),"--data",str(n),"--save-to",str(n/"files"),"--no-clipboard","--pretend-network",PHONE]); time.sleep(1.5); check("starting again clears the box",a.state()["waiting"]==[] and not list((n/"waiting").iterdir())); check("the phone stays linked",a.phone("GET","box")[0]==200)
finally: a.stop()
c.done("laptop to phone")
