# A real update: builds an older and a newer version that look for updates on this computer instead of
# GitHub, with a signing key made for this test, and lets the older one replace itself.
import common as c, functools, http.server, os, pathlib, re, shutil, subprocess, tempfile, threading, time
from common import check
root=pathlib.Path(__file__).resolve().parents[1]; work=pathlib.Path(tempfile.mkdtemp(prefix="phonedrop_update_")); src=work/"src_copy"; web=work/"web"; program=work/"program"/"PhoneDrop.exe"
target=pathlib.Path(os.environ.get("CARGO_TARGET_DIR") or work/"target"); PORT=8783; WEB=8784+c.SHIFT; OLD,NEW="9.8.0","9.10.0"
env={**os.environ,"CARGO_TARGET_DIR":str(target),"SIGNING_KEY_FILE":str(work/"key.txt")}
def cargo(*what):
    r=subprocess.run(["cargo",*what],cwd=src,env=env,capture_output=True,text=True,encoding="utf-8",errors="replace")
    if r.returncode: raise SystemExit("cargo failed: "+r.stderr[-1500:])
    return r.stdout.strip()
def change(file,*pairs):
    t=(src/file).read_text("utf-8")
    for old,new in pairs: t,n=re.subn(old,new,t,count=1,flags=re.M); assert n,(file,old)
    (src/file).write_text(t,"utf-8",newline="\n")
def announce(seed,exe): (work/"key.txt").write_text(seed); change("src/news.rs",(r'^pub const KEY: &str = ".*"','pub const KEY: &str = "'+cargo("run","-q","--example","publish","--","key")+'"')); cargo("run","-q","--example","publish","--",NEW,str(exe)); return (src/"update.txt").read_text("utf-8")
class Files(http.server.SimpleHTTPRequestHandler):
    def log_message(s,*a): pass
    def do_GET(s):  # GitHub sends you on to another address, too
        if s.path.startswith("/files/"): s.send_response(302); s.send_header("Location",f"http://127.0.0.1:{WEB}/elsewhere/{s.path[7:]}"); s.end_headers()
        else: super().do_GET()
def ours():  # only copies in this test's own folder
    out=subprocess.run(["powershell","-NoProfile","-Command",f"Get-CimInstance Win32_Process -Filter \"Name='PhoneDrop.exe'\" | Where-Object ExecutablePath -like '{work}*' | ForEach-Object ProcessId"],capture_output=True,text=True).stdout; return [int(x) for x in out.split()]
a=None
try:
    for d in ("src","web","assets","shortcuts","examples","docs",".cargo"): shutil.copytree(root/d,src/d)
    for f in ("Cargo.toml","Cargo.lock","build.rs"): shutil.copy(root/f,src/f)
    mine,theirs="11"*32,"22"*32; built=target/"debug"/"PhoneDrop.exe"; program.parent.mkdir(); place=web/"elsewhere"/f"v{NEW}"; place.mkdir(parents=True)
    change("src/update.rs",(r'^const NEWS: .*',f'const NEWS: &str = "http://127.0.0.1:{WEB}/update.txt";'),(r'^const FILES: .*',f'const FILES: &str = "http://127.0.0.1:{WEB}/files";'))
    (work/"key.txt").write_text(mine); key=cargo("run","-q","--example","publish","--","key"); change("src/news.rs",(r'^pub const KEY: &str = ".*"',f'pub const KEY: &str = "{key}"'))
    change("Cargo.toml",(r'^version = ".*"',f'version = "{OLD}"')); cargo("build","-q"); shutil.copy(built,program)
    change("Cargo.toml",(r'^version = ".*"',f'version = "{NEW}"')); cargo("build","-q"); shutil.copy(built,work/"new.exe")
    wrong=announce(theirs,work/"new.exe"); right=announce(mine,work/"new.exe"); old=program.read_bytes(); new=(work/"new.exe").read_bytes()
    threading.Thread(target=http.server.ThreadingHTTPServer(("127.0.0.1",WEB),functools.partial(Files,directory=str(web))).serve_forever,daemon=True).start()

    c.EXE=str(program); a=c.App(PORT,"--no-clipboard"); up=lambda: a.state()["update"]
    check("starts as the older version",up()["version"]==OLD and up()["newer"] is None and up()["looks"],up())
    r=a.page("look-for-updates"); check("nothing announced yet: says so",r[0]==502 and b"404" in r[1],r[:2]); r=a.page("update"); check("nothing to install",r[0]==409,r[:2])
    (web/"update.txt").write_text(wrong,"utf-8",newline="\n"); r=a.page("look-for-updates"); check("not signed by the publisher: ignored",r[0]==502 and up()["newer"] is None,r[:2])
    (web/"update.txt").write_text(right.replace(NEW,"9.11.0"),"utf-8",newline="\n"); r=a.page("look-for-updates"); check("changed after signing: ignored",r[0]==502 and up()["newer"] is None,r[:2])
    (web/"update.txt").write_text(right,"utf-8",newline="\n"); r=a.page("look-for-updates"); check("finds the newer one",r[0]==200 and up()["newer"]["version"]==NEW and up()["newer"]["points"],(r[:2],up()))
    r=a.req("POST","/api/update"); check("a website can't start it",r[0]==403); r=a.phone("POST","api/update",h={"X-Phone-Drop":"1"}); check("nor can a phone",r[0] in (403,404),r[:2])
    for name,wrong_file in (("missing",None),("tampered with",new[:-9]+b"x"*9),("too long",new+b"x"),("cut off",new[:-5000])):
        (place/"PhoneDrop.exe").unlink(missing_ok=True)
        if wrong_file: (place/"PhoneDrop.exe").write_bytes(wrong_file)
        r=a.page("update"); check(name+": not used",r[0]==409 and program.read_bytes()==old and up()["version"]==OLD and not up()["installing"] and sorted(x.name for x in program.parent.iterdir())==["PhoneDrop.exe"],r[:2])
    (place/"PhoneDrop.exe").write_bytes(new); (a.data/"tmp"/"video").write_bytes(b"x"); r=a.page("update"); check("waits while something comes in",r[0]==409 and b"still coming in" in r[1] and program.read_bytes()==old,r[:2]); (a.data/"tmp"/"video").unlink()

    a.send("from the phone"); a.page("send/text","for the phone 👋".encode()); a.page("send/file/Plan.pdf",b"%PDF-plan"); before=a.state(); first=ours()
    start=time.time(); r=a.page("update"); check("installs it",r[0]==200,r[:2]); version=None
    while version!=NEW and time.time()-start<20:
        time.sleep(.1)
        try: version=up()["version"]
        except (OSError,ValueError): pass
    print(f"back as the newer version after {time.time()-start:.1f} s"); check("is the newer version now",version==NEW and program.read_bytes()==new,version); time.sleep(1); now=a.state()
    check("one copy, and it's another one",len(ours())==1 and ours()!=first,(first,ours())); check("nothing is left in its folder",[x.name for x in program.parent.iterdir()]==["PhoneDrop.exe"],list(program.parent.iterdir()))
    check("what was waiting still waits",now["waiting"]==before["waiting"] and len(now["waiting"])==2,[(x[k],y[k]) for x,y in zip(now["waiting"],before["waiting"]) for k in x if x[k]!=y[k]]); check("list, phones and networks are the same",all(now[x]==before[x] for x in ("items","phones","networks")),[(x,[{k:(m[k],n[k]) for k in m if m[k]!=n[k]} for m,n in zip(now[x],before[x])],len(now[x]),len(before[x])) for x in ("items","phones","networks") if now[x]!=before[x]])
    for _ in range(50):
        try: r=a.phone("GET","collect"); break
        except OSError: time.sleep(.1)
    import json; f=json.loads(r[1]); check("the phone gets it all at its old address",f["text"].startswith("for the phone") and a.phone("GET",f["files"][0]["address"].split(a.key+"/",1)[1])[1]==b"%PDF-plan",f)
    r=a.page("look-for-updates"); check("and is the newest",r[0]==200 and up()["newer"] is None,(r[:2],up())); a.page("updates/off"); check("can be turned off",not up()["looks"]); a.page("updates/on"); check("and on",up()["looks"])
finally:
    for pid in ours(): subprocess.run(["taskkill","/F","/PID",str(pid)],capture_output=True)
    time.sleep(.5)
    if a: a.stop()
    shutil.rmtree(work,ignore_errors=True)
c.done("update")
