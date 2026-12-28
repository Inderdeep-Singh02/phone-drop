# Sending to the phone without the page: files given to the program, and the menus it puts itself in.
import common as c, io, json, os, pathlib, shutil, subprocess, tempfile, time, zipfile
from common import check, EXE
ps=lambda x: subprocess.run(["powershell","-NoProfile","-Command",x],capture_output=True,text=True,encoding="utf-8").stdout.strip()
menus=pathlib.Path(tempfile.mkdtemp(prefix="phonedrop_menus_")); mine=pathlib.Path(tempfile.mkdtemp(prefix="phonedrop_mine_")); link=menus/"Phone Drop.lnk"
give=lambda port,data,*what: subprocess.run([EXE,"--port",str(port),"--data",str(data),"--menus",str(menus),*map(str,what)],timeout=60).returncode
a=c.App(8786,"--no-clipboard","--menus",str(menus)); late=None
try:
    check("puts itself in the menus",link.exists() and a.state()["inMenus"]); check("and the entry starts this program",os.path.normcase(ps(f"(New-Object -ComObject WScript.Shell).CreateShortcut('{link}').TargetPath"))==os.path.normcase(os.path.abspath(EXE)))
    one=mine/"Report & plan 100% – हिंदी.pdf"; one.write_bytes(os.urandom(3_000_000)); two=mine/"photo.jpg"; two.write_bytes(c.pic("JPEG")); (mine/"folder").mkdir(); (mine/"empty.txt").touch()
    check("takes two files",give(a.port,a.data,one,two)==0); w=a.state()["waiting"]; check("names and sizes are right",[(x["name"],x["size"],x["kind"]) for x in w]==[("photo.jpg",two.stat().st_size,"photo"),(one.name,3_000_000,"file")],w)
    f=json.loads(a.phone("GET","collect")[1]); path=lambda u: u.split(a.key+"/",1)[1]; check("the phone gets them whole",a.phone("GET",path(f["files"][0]["address"]))[1]==one.read_bytes() and a.phone("GET",path(f["photos"][0]))[1]==two.read_bytes(),f); check("the originals are still there",one.exists() and two.exists())
    n=len(a.state()["waiting"]); check("says no to a missing and an empty file",[give(a.port,a.data,x) for x in (mine/"gone.txt",mine/"empty.txt")]==[1,1] and len(a.state()["waiting"])==n)
    # folders: as a ZIP with the folder in it
    top=mine/"Reise – हिंदी"; (top/"empty").mkdir(parents=True); (top/"in"/"it").mkdir(parents=True); shutil.copy(one,top/"in"/"it"/"plan.pdf"); (top/"none.txt").touch(); shutil.copy(two,top/"photo.jpg"); os.utime(top/"photo.jpg",(1e9,1e9)); (top/"desktop.ini").write_text("x"); subprocess.run(["attrib","+h","+s",str(top/"desktop.ini")])
    for name,to in (("loop",top),("other",menus)): subprocess.run(["cmd","/c","mklink","/J",str(top/"in"/name),str(to)],capture_output=True)
    check("takes a folder",give(a.port,a.data,top)==0); w=a.state()["waiting"][0]; raw=a.data/"waiting"/w["id"]; z=zipfile.ZipFile(raw) if zipfile.is_zipfile(raw) else None; names=sorted(z.namelist()) if z else None; T=top.name+"/"
    check("as a ZIP with all of it, and no links",w["name"]==top.name+".zip" and w["kind"]=="file" and names==sorted([T,T+"empty/",T+"in/",T+"in/it/",T+"in/it/plan.pdf",T+"none.txt",T+"photo.jpg"]) and z.testzip() is None and z.read(T+"in/it/plan.pdf")==one.read_bytes(),(w["name"],names)); check("with the files' own times",z and time.mktime((*z.getinfo(T+"photo.jpg").date_time,0,0,-1))==1e9)
    if z: z.close(); out=mine/"out"; shutil.copy(raw,mine/"t.zip"); e=ps(f"Expand-Archive -LiteralPath '{mine/'t.zip'}' -DestinationPath '{out}'; (Get-ChildItem -LiteralPath '{out}' -Recurse).Count"); check("Windows opens it",e=="7" and (out/T/"in"/"it"/"plan.pdf").read_bytes()==one.read_bytes() and (out/T/"empty").is_dir(),e)
    (mine/"plain"/"sub").mkdir(parents=True); (mine/"plain"/"sub"/"a.txt").write_text("a"); give(a.port,a.data,mine/"plain"); s=subprocess.run(["tar","-tf",str(a.data/"waiting"/a.state()["waiting"][0]["id"])],capture_output=True,text=True); check("and so does libarchive, which Macs use",s.returncode==0 and sorted(s.stdout.split())==["plain/","plain/sub/","plain/sub/a.txt"],s)
    # one that can't be read doesn't keep the others back
    n=len(a.state()["waiting"]); held=subprocess.Popen(["powershell","-NoProfile","-Command",f"$f=[IO.File]::Open('{top/'photo.jpg'}','Open','Read','None'); 'held'; Start-Sleep 60"],stdout=subprocess.PIPE); held.stdout.readline()
    check("sends the others",give(a.port,a.data,mine/"gone.txt",top/"photo.jpg",two,top,one)==0 and [x["name"] for x in a.state()["waiting"][:-n or None]]==[one.name,top.name+".zip","photo.jpg"],[x["name"] for x in a.state()["waiting"]]); raw=a.data/"waiting"/a.state()["waiting"][1]["id"]; check("and the rest of a folder",zipfile.is_zipfile(raw) and T+"photo.jpg" not in zipfile.ZipFile(raw).namelist() and T+"none.txt" in zipfile.ZipFile(raw).namelist()); held.kill(); held.wait()
    big=mine/"big.bin"; f=open(big,"wb"); f.close(); subprocess.run(["fsutil","sparse","setflag",str(big)],capture_output=True); f=open(big,"r+b"); f.seek(5<<30); f.write(b"x"); f.close(); n=len(a.state()["waiting"]); t=time.time(); check("too large is said before anything is read",give(a.port,a.data,big)==1 and give(a.port,a.data,mine)==1 and time.time()-t<5 and len(a.state()["waiting"])==n,time.time()-t); big.unlink()
    many=mine/"m"; many.mkdir(); [(many/f"{i}.txt").write_text(str(i)) for i in range(300)]; [a.page("unsend/"+x["id"]) for x in a.state()["waiting"]]; t=time.time(); check("300 files at once",give(a.port,a.data,*many.iterdir())==0 and len(a.state()["waiting"])==300); print(f"300 files took {time.time()-t:.1f} s")
    a.page("in-menus/off"); check("the switch takes it out",not link.exists() and not a.state()["inMenus"]); a.p.kill(); a.p.wait()
    late=c.App(8786,"--no-clipboard","--menus",str(menus)); shutil.copy(a.data/"menus.txt",late.data/"menus.txt"); late.page("in-menus/off"); late.p.kill(); late.p.wait()
    late.p=subprocess.Popen([EXE,"--tray","--port",str(late.port),"--data",str(late.data),"--menus",str(menus),"--no-clipboard"]); time.sleep(1.5); check("and it stays out",not link.exists() and not late.state()["inMenus"]); late.page("in-menus/on"); check("until it's wanted again",link.exists()); late.p.kill(); late.p.wait()
    late.p=subprocess.Popen([EXE,"--port",str(late.port),"--data",str(late.data),"--menus",str(menus),"--no-clipboard",str(two)])
    for _ in range(60):
        time.sleep(.1)
        try:
            if late.state()["waiting"]: break
        except OSError: pass
    check("not running yet: starts and takes the file",[x["name"] for x in late.state()["waiting"]]==["photo.jpg"])
finally:
    a.stop()
    if late: late.stop()
    for x in ("loop","other"): subprocess.run(["cmd","/c","rmdir",str(mine/"Reise – हिंदी"/"in"/x)],capture_output=True)
    for x in (menus,mine): shutil.rmtree(x,ignore_errors=True)
c.done("send from anywhere")
