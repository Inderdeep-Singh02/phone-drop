# Sending to the phone without the page: files given to the program, and the menus it puts itself in.
import common as c, json, os, pathlib, shutil, subprocess, tempfile, time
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
    n=len(a.state()["waiting"]); check("says no to a folder, a missing and an empty file",[give(a.port,a.data,x) for x in (mine/"folder",mine/"gone.txt",mine/"empty.txt")]==[1,1,1] and len(a.state()["waiting"])==n)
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
    for x in (menus,mine): shutil.rmtree(x,ignore_errors=True)
c.done("send from anywhere")
