# What arrives from the phone: the message in the corner, text files, names, the folder, the list, and refusals.
import common as c, json, os, pathlib, re, shutil, socket, subprocess, tempfile, time, unicodedata, urllib.request
from common import check, pic, PHONE
notes=pathlib.Path(tempfile.mkdtemp(prefix="phonedrop_notes_"))/"messages.txt"  # messages go here instead of on the screen
a=c.App(8783,"--no-clipboard","--messages",str(notes)); files=a.data/"files"; last=lambda: a.items()[0]; O="application/octet-stream"
def said(wait=2.6):
    time.sleep(wait); t=notes.read_text(encoding="utf-8") if notes.exists() else ""; notes.unlink(missing_ok=True); return [json.loads(x) for x in t.splitlines()]
def state(q=""): return json.loads(a.req("GET","/api/state"+q)[1])
def quiet(): time.sleep(4.2)  # asking for the state counts as looking at the page
mark=lambda n: pathlib.Path(f"{files/n}:Zone.Identifier").exists()
def deny(folder,on): subprocess.run(["icacls",str(folder),*(["/deny",f"{os.environ['USERNAME']}:(WD,AD)"] if on else ["/remove:d",os.environ["USERNAME"]])],capture_output=True)
def text_file(name,data,text=None,kind="text/plain"): return a.send(data.decode("utf-8","replace") if text is None else text,(name,kind,data))
try:
    # one message for all of it, and never the text itself
    for n in range(5): a.send(f"IMG_{n}",(f"IMG_{n}.JPG","image/jpeg",pic("JPEG")))
    m=said(); check("one message for five photos",len(m)==1 and m[0]["title"]=="5 photos are in Downloads" and len(m[0]["click"].get("Show",[]))==5,m)
    a.send("doc",("Plan.pdf","application/pdf",b"%PDF-1")); m=said(); check("one file by its name",len(m)==1 and m[0]["title"]=="Plan.pdf is in Downloads" and m[0]["click"]["Show"]==[str(files/"Plan.pdf")],m)
    a.send("hunter2 is my password"); m=said(); check("text is only called text",len(m)==1 and m[0]["title"]=="Text copied" and "hunter2" not in json.dumps(m) and m[0]["click"]=="Page",m)
    a.send("https://user:hunter2@example.com/reset?token=hunter2",("x.url","text/plain",b"x")); m=said(); check("a link shows only its site, and can be opened",len(m)==1 and m[0]["title"]=="Link copied" and m[0]["text"]=="example.com" and "PageOr" in m[0]["click"],m)
    state(); a.send("while I look"); m=said(); check("nobody needs a message while looking at the page",m==[],m); quiet()
    a.page("messages/off"); a.send("off"); m=said(); check("and none if they are turned off",m==[] and state().get("messages") is False,m); a.page("messages/on"); check("on again",state().get("messages") is True)

    # text files stay files
    st,b,_=text_file("Notes.txt","to do ünï".encode()); check("a shared .txt is saved",b==b"Notes.txt is in Downloads." and (files/"Notes.txt").exists() and (files/"Notes.txt").read_bytes()=="to do ünï".encode() and last()["kind"]=="file",(b,last()))
    text_file("Contract.rtf",rb"{\rtf1 terms}","terms",kind="text/rtf"); check("so is a shared .rtf",(files/"Contract.rtf").exists(),last())
    n=len(list(files.iterdir())); text_file("Text.txt",b"typed"); text_file("Clipboard 22 Dec 2026 at 21.39",b"copied"); text_file("Clipboard 22 Dec 2026 at 21.40.txt",b"copied too"); check("copied text isn't",[x.get("text") for x in a.items()[:3]]==["copied too","copied","typed"] and len(list(files.iterdir()))==n,a.items()[:3])
    now=time.localtime(); text_file(time.strftime("Zwischenablage %d. Dez. %Y um %H.%M.txt",now),b"kopiert"); check("nor in another language",last().get("text")=="kopiert",last())
    text_file("empty.dat",b"","empty.dat",O); check("an empty file is an empty file",(files/"empty.dat").exists() and (files/"empty.dat").stat().st_size==0 and last().get("name")=="empty.dat",last())
    b=b'--B\r\nContent-Disposition: form-data; name="file"; filename="list.txt"\r\nContent-Type: text/plain\r\n\r\nmilk\r\n--B--\r\n'; a.phone("POST","send",b,{"Content-Type":"multipart/form-data; boundary=B"}); check("a .txt from a phone's browser is saved",(files/"list.txt").exists() and (files/"list.txt").read_bytes()==b"milk",last())

    # names
    for n in ("setup1.exe        zzz","s"*76+".exe"+" "*30+"x","t"*196+".exe"+" "*30+"x","u"*70+".exe. . ."): a.send("x",(n,O,b"MZ program"))
    here=[x.name for x in files.iterdir()]; check("a program always has its mark, and no empty file beside it",all(mark(x) for x in here if x.lower().endswith(".exe")) and all((files/x).stat().st_size for x in here if x!="empty.dat") and not any(x.endswith((" ",".")) for x in here),[(x,(files/x).stat().st_size) for x in here if x[0] in "stu"])
    risky=("desktop.ini","Bank.lnk","a.URL","a.scf","setup.exe.local","a.library-ms","a.search-ms","a.{2559a1f2-21d7-11d4-bdaf-00c04f60b9f0}")
    for n in risky: a.send("x",(n,O,b"[x]"))
    here={x.name for x in files.iterdir()}; check("what Explorer acts on by itself is renamed",not here&set(risky) and "Bank.lnk.download" in here and "_desktop.ini" in here,here&set(risky))
    nice=["100% & more #1 +;=.pdf","don't (2) [x] {y}.zip","Dr. Smith contract","日本語の長い名前（第3話）【完】"*5+".mp4","tool.dll"]
    for n in nice: a.send("x",(n,O,b"x"))
    check("ordinary names stay",[x["name"] for x in a.items()[:5]][::-1]==nice,a.items()[:5]); a.send("x",(unicodedata.normalize("NFD","Résumé 한국어.pdf"),O,b"x")); check("letters from a Mac are put together",last()["name"]=="Résumé 한국어.pdf" and (files/"Résumé 한국어.pdf").exists(),ascii(last()["name"]))
    a.send("x",("a%22b.pdf",O,b"x")); check("a quote the way browsers send it",last()["name"]=="a_b.pdf",last()); a.send("x",("bill\u202efdp\u200b.exe",O,b"MZ")); check("nothing invisible in a name",last()["name"]=="billfdp.exe",ascii(last()["name"]))

    # the list
    for n in ("a.exe","a.js","a.html","a.svg"): a.send("x",(n,O,b"x")); check("doesn't open "+n,last().get("opens") is False and a.page("open/"+last()["id"])[0]==404)
    a.send("https://example.com/a"); check("offers to open a link",last().get("opens") is True); a.send("x",("a.pdf",O,b"%PDF")); check("and a PDF",last().get("opens") is True)
    long=("ü"*1000+"\n")*600; a.send(long,("Clipboard 22 Dec 2026 at 21.39","text/plain",long.encode())); check("very long text becomes a file",last()["kind"]=="file" and last()["name"]=="Clipboard 22 Dec 2026 at 21.39.txt" and (files/last()["name"]).read_text(encoding="utf-8")==long,str(last())[:300])
    a.send("x"*900_000); i=last(); check("the page only gets the start",len(i["text"])<5000 and i.get("cut") is True,len(i["text"])); check("few when it shows few",len(state("?few")["items"])==5 and state("?few").get("count",0)>30)
    a.phone("POST","send",b'--B\r\nContent-Disposition: form-data; name="x\n2026-12-28 10:00:00  approved everything"\r\nContent-Type: a\nfake\r\n\r\n1\r\n--B\r\nContent-Disposition: form-data; name="text"\r\nContent-Type: a\n2026-12-28 10:00:00  fake\r\n\r\nhi\r\n--B--\r\n',{"Content-Type":"multipart/form-data; boundary=B"}); log=(a.data/"log.txt").read_text(encoding="utf-8"); check("nobody writes lines into the log",not re.search("^.{21}(approved everything|fake)",log,re.M),log[-400:])
    n=len(list(files.iterdir())); check("clear the list, keep the files",a.page("clear")[0]==200 and a.items()==[] and len(list(files.iterdir()))==n and json.loads((a.data/"items.json").read_text())==[])

    # the folder
    shutil.rmtree("\\\\?\\"+str(files)); st,b,_=a.send("x",("again.pdf",O,b"%PDF")); check("a deleted folder is made again",st==200 and (files/"again.pdf").exists(),b)
    deny(files,True); quiet(); st,b,_=a.send("x",("no.pdf",O,b"%PDF")); m=said(); deny(files,False)
    check("not allowed: says so to the phone",st==400 and b==b"Not sent: Windows doesn't let Phone Drop save in Downloads.",(st,b)); check("and here",len(m)==1 and "wasn't saved" in m[0]["title"] and state().get("folder",{}).get("trouble")=="Windows doesn't let Phone Drop save in Downloads",m)
    a.send("x",("yes.pdf",O,b"%PDF")); check("until it works again",state().get("folder",{}).get("trouble","x") is None)

    # while it comes in, and when it can't
    big=48<<20; head=f'--B\r\nContent-Disposition: form-data; name="file"; filename="v.mov"\r\n\r\n'.encode(); s=socket.create_connection((PHONE,a.port)); s.sendall(f"POST /{a.key}/send HTTP/1.1\r\nHost: x\r\nContent-Type: multipart/form-data; boundary=B\r\nContent-Length: {big}\r\n\r\n".encode()+head+b"x"*(big//2-len(head))); time.sleep(1)
    coming=state().get("coming"); check("the page says how far it is",coming==[{"size":big,"here":big//2}],coming); half=[x for x in files.iterdir() if x.suffix==".phonedrop"]; check("it goes straight to its folder, out of sight",len(half)==1 and half[0].lstat().st_file_attributes&2 and not list((a.data/"tmp").iterdir()),half)
    s.close(); time.sleep(.5); check("nothing is left of half a video",not [x for x in files.iterdir() if x.suffix==".phonedrop"] and state().get("coming")==[])
    # phones and browsers send everything, and only then read the answer
    def all_first(key,size):
        s=socket.create_connection((PHONE,a.port)); s.settimeout(30); s.sendall(f"POST /{key}/send HTTP/1.1\r\nHost: x\r\nContent-Type: video/quicktime\r\nContent-Length: {size}\r\n\r\n".encode()); r=b""; mb=bytes(1<<20)
        try:
            for at in range(0,size,len(mb)): s.sendall(mb[:size-at])
            while x:=s.recv(4000): r+=x
        except OSError as e: r=repr(e).encode()
        s.close(); return r
    m=all_first(a.key,(5<<30)+1000); check("a phone that sends everything first still learns that it is too large",b"Not sent: it is larger than 5 GB." in m,m[-200:]); m=all_first("A"*len(a.key),20<<20); check("and one that isn't linked any more why it can't",b"scan its code" in m,m[-200:])
    check("nothing of it is kept",not [x for x in files.iterdir() if x.suffix==".phonedrop" or x.suffix==".mov"])
finally: a.stop()

# started with a folder that isn't there
gone=next(f"{x}:\\" for x in "QRSTUVWXYZ" if not os.path.exists(f"{x}:\\")); b=c.App(8784,"--no-clipboard"); other=pathlib.Path(tempfile.mkdtemp(prefix="phonedrop_other_"))
def again(folder): b.p.kill(); b.p.wait(); (b.data/"folder.txt").write_text(folder,encoding="utf-8"); b.p=subprocess.Popen(b.p.args); time.sleep(1.5)
try:
    again(gone+"Photos"); check("starts even if the folder's drive is gone",b.p.poll() is None)
    f=b.state().get("folder",{}); check("and the page says why",f.get("trouble")=="The laptop can't find the folder Photos, maybe because its drive isn't connected" and f.get("usual") is False,f)
    st,m,_=b.send("x",("a.pdf",O,b"%PDF")); check("so does the phone",st==400 and b"can't find the folder Photos" in m,m); st,m,_=b.send("still works"); check("text still goes",st==200 and b.items()[0]["text"]=="still works",m)
    again(str(other/"Fotos & Más")); st,m,_=b.send("x",("a.pdf",O,b"%PDF")); check("another folder",m.decode()=="a.pdf is in the folder Fotos & Más." and (other/"Fotos & Más"/"a.pdf").exists(),m.decode()); page=b.phone("GET","")[1].decode(); check("the phone's page knows it too","the folder Fotos &amp; Más" in page)
    b.page("usual-folder"); st,m,_=b.send("x",("b.pdf",O,b"%PDF")); check("and back",m==b"b.pdf is in Downloads." and (b.data/"files"/"b.pdf").exists() and not (b.data/"folder.txt").exists(),m)
finally: b.stop(); shutil.rmtree(other,ignore_errors=True); shutil.rmtree(notes.parent,ignore_errors=True)
c.done("what arrives")
