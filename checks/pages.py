# The two pages, used in a browser without a window: dropping folders, several phones, sending and downloading.
import common as c, io, json, os, pathlib, shutil, subprocess, sys, tempfile, time, zipfile
from browser import Browser
from common import check, pic, PHONE
LOOK=pathlib.Path(sys.argv[1]) if len(sys.argv)>1 else None  # a folder for pictures of the pages, to look at
real=c.downloads(); a=c.App(8791,"--no-clipboard"); mine=pathlib.Path(tempfile.mkdtemp(prefix="phonedrop_pages_")); b=p=None; rows=lambda: a.state()["waiting"]; clear=lambda: [a.page("unsend/"+x["id"]) for x in rows()]
WATCH="window.seen=[]; new MutationObserver(()=>seen.push(document.querySelector('%s').textContent)).observe(document.querySelector('%s'),{childList:true,characterData:true,subtree:true})"
def look(who,name):
    if LOOK: time.sleep(.3); who.picture(LOOK/f"{name}.png")
def huge(name):  # as large as a video that is too long, without using the disk
    f=mine/name; f.touch(); subprocess.run(["fsutil","sparse","setflag",str(f)],capture_output=True)
    with open(f,"r+b") as x: x.seek(5<<30); x.write(b"x")
    return f
try:
    top=mine/"Reise – हिंदी"; (top/"empty").mkdir(parents=True); (top/"in"/"it").mkdir(parents=True); blob=os.urandom(3_000_000); (top/"in"/"it"/"b.bin").write_bytes(blob); (top/"a.txt").write_bytes(b"hello"); (top/"none.txt").touch(); (top/"desktop.ini").touch(); os.utime(top/"a.txt",(1e9,1e9))
    for i in range(130): (top/"in"/f"{i}.txt").write_text(str(i))  # browsers hand out a hundred at a time
    subprocess.run(["cmd","/c","mklink","/J",str(top/"in"/"loop"),str(top)],capture_output=True); plan=mine/"plan.pdf"; plan.write_bytes(b"%PDF"*1000); long=mine/"long.bin"; long.write_bytes(os.urandom(80_000_000)); big=huge("big.bin")
    b=Browser(f"http://localhost:{a.port}/"); text=lambda x: b.js(f"document.querySelector('{x}').textContent"); idle=lambda: (time.sleep(.3),b.until("!document.querySelector('#add').disabled",60))
    b.drop(top,plan); idle(); w=rows(); check("dropping a folder and a file",[x["name"] for x in w]==["plan.pdf",top.name+".zip"] and text("#trouble")=="",([x["name"] for x in w],text("#trouble")))
    z=next((a.data/"waiting"/x["id"] for x in w if x["name"].endswith(".zip")),None); z=zipfile.ZipFile(io.BytesIO(z.read_bytes())) if z else None; T=top.name+"/"; names=sorted(z.namelist()) if z else []
    check("the folder is whole",names==sorted([T,T+"empty/",T+"in/",T+"in/it/",T+"in/it/b.bin",T+"a.txt",T+"none.txt",*(f"{T}in/{i}.txt" for i in range(130))]) and z.testzip() is None and z.read(T+"in/it/b.bin")==blob and time.mktime((*z.getinfo(T+"a.txt").date_time,0,0,-1))==1e9,names[:9])
    clear(); b.js(WATCH%("#add","#add")); b.drop(long); idle(); seen=b.js("seen"); check("says how far a large one is",any(x.endswith("%") for x in seen) and rows()[0]["size"]==80_000_000 and text("#add")=="Send",seen[:5])
    clear(); held=subprocess.Popen(["powershell","-NoProfile","-Command",f"$f=[IO.File]::Open('{top/'a.txt'}','Open','Read','None'); 'held'; Start-Sleep 60"],stdout=subprocess.PIPE); held.stdout.readline()
    b.drop(big,plan,top/"a.txt"); idle(); check("what can't be added doesn't keep the others back",[x["name"] for x in rows()]==["plan.pdf"] and text("#trouble")=="Not added: big.bin, a.txt. big.bin is larger than 5 GB.",([x["name"] for x in rows()],text("#trouble"))); look(b,"laptop_not_added")
    b.drop(top/"a.txt"); idle(); check("one that is open elsewhere",text("#trouble")=="a.txt can't be read.",text("#trouble")); held.kill(); held.wait()
    clear(); b.js("document.querySelector('#text').value='long text '.repeat(300000); document.querySelector('#add').click()"); check("a text of 3 MB",b.until("document.querySelector('#text').value==''") and rows()[0]["name"]=="Text.txt",(text("#trouble"),len(rows())))
    # several phones
    hidden=lambda: b.js("document.querySelector('#whom').hidden"); check("nothing to choose or rename with one phone",hidden() and b.js("[...document.querySelectorAll('#phones button')].map(x=>x.textContent)")==["Remove"]); look(b,"laptop_one_phone"); other=a.link(); b.until("!document.querySelector('#whom').hidden"); ids=[x["id"] for x in a.state()["phones"]]
    check("two phones to choose from",not hidden() and b.js("[...document.querySelectorAll('#to option')].map(x=>x.textContent)")==["Any phone","iPhone","iPhone 2"] and b.js("document.querySelector('#to').value")=="any")
    b.js("document.querySelector('#open-settings').click()"); b.words="Mum's iPhone"; b.js("[...document.querySelectorAll('#phones button')].find(x=>x.ariaLabel=='Rename: iPhone 2').click()"); check("renaming",b.until("[...document.querySelectorAll('#to option')].some(x=>x.textContent==\"Mum's iPhone\")") and b.said==["What do you want to call this phone?"],b.said)
    b.js(f"document.querySelector('#to').value='{ids[1]}'; document.querySelector('#to').dispatchEvent(new Event('change'))"); check("choosing one",b.until("document.querySelector('#hint').textContent.includes('Mum')") and [x["chosen"] for x in a.state()["phones"]]==[False,True]); clear(); a.page("send/text",b"see you at 5"); b.drop(plan); idle(); check("who it is for",b.until("document.querySelector('#waiting').textContent.split(\"Waiting for Mum's iPhone\").length==3"),text("#waiting")); look(b,"laptop_phones"); b.js("scrollTo(0,0)")
    labels=b.js("[...document.querySelectorAll('button')].filter(x=>x.offsetParent&&x.textContent=='Remove').map(x=>x.ariaLabel)"); check("buttons say what they belong to",sorted(labels)==sorted(["Remove: iPhone","Remove: Mum's iPhone","Remove: plan.pdf","Remove: see you at 5"]),labels); check("no errors on the page",not [x for x in b.said if x.startswith("ERROR")],b.said)
    b.go(f"http://localhost:{a.port}/"); b.do("Emulation.setDeviceMetricsOverride",width=390,height=800,deviceScaleFactor=2,mobile=True); b.do("Emulation.setEmulatedMedia",features=[{"name":"prefers-color-scheme","value":"dark"}]); b.js("document.querySelector('#open-settings').click()"); check("fits on a narrow screen",b.js("document.documentElement.scrollWidth")<=390,b.js("document.documentElement.scrollWidth")); look(b,"laptop_narrow_dark"); b.stop(); b=None; a.page("send-to/any"); clear()
    # the phone's page
    got=mine/"got"; got.mkdir(); p=Browser(f"http://{PHONE}:{a.port}/{a.key}/",390,800,agent="Mozilla/5.0 (Linux; Android 16; Pixel 9) AppleWebKit/537.36 Chrome/143 Mobile Safari/537.36",downloads=got); news=lambda: p.js("document.querySelector('#news').textContent"); free=lambda: (time.sleep(.3),p.until("!document.querySelector('#pick').disabled",60)); button=lambda x: f"[...document.querySelectorAll('a,button')].find(x=>x.offsetParent&&x.ariaLabel=={json.dumps(x)})"
    p.js(WATCH%("#report","#report")); p.choose("#files",long); free(); seen=p.js("seen"); check("says how far it is",any("%" in x for x in seen) and news()=="long.bin is in Downloads.",(seen[:4],news())); check("without reading every number aloud",p.js("document.querySelector('#percent').ariaHidden")=="true")
    p.choose("#files",plan,big,top/"a.txt",top/"in"/"7.txt"); free(); again="!document.querySelector('#again').hidden"; check("one that fails doesn't stop the others",news()=="3 of 4 sent. Not sent: big.bin (it is larger than 5 GB)." and not p.js(again) and len(a.items())==4,(news(),len(a.items()))); look(p,"phone_not_sent"); time.sleep(3.3); check("and it goes on saying so",news().startswith("3 of 4 sent"),news())
    a.p.kill(); a.p.wait(); p.choose("#files",plan,top/"in"/"8.txt"); free(); check("the laptop is gone",news().startswith("0 of 2 sent. Not sent: plan.pdf, 8.txt. Can't reach the laptop.") and p.js(again),news()); n=lambda: len(a.items())
    a.p=subprocess.Popen([c.EXE,"--tray","--port",str(a.port),"--data",str(a.data),"--save-to",str(a.data/"files"),"--no-clipboard","--pretend-network",PHONE]); time.sleep(2); before=n(); p.js("document.querySelector('#again').click()"); free(); check("trying again sends the rest",news()=="2 files are in Downloads." and n()==before+2 and not p.js(again),(news(),n()-before))
    a.page("send/file/one.pdf",blob); check("one file has no ZIP",p.until("document.querySelectorAll('#waiting .card').length==1") and p.js("document.querySelector('#all').hidden")); a.page("send/file/IMG_1.heic",b"\0\0\0\x18ftypheic"+bytes(40)); a.page("send/file/look.jpg",pic("JPEG")); a.page("send/text",b"hello there")
    check("a photo that this browser can't show can be downloaded",p.until("[...document.querySelectorAll('#waiting a')].some(x=>x.ariaLabel=='Download: IMG_1.heic')")); check("buttons say what they belong to there too",p.js("[...document.querySelectorAll('#waiting .button')].map(x=>x.ariaLabel)")==["Copy: hello there","Done: look.jpg","Download: IMG_1.heic","Download: one.pdf"],p.js("[...document.querySelectorAll('#waiting .button')].map(x=>x.ariaLabel)")); look(p,"phone")
    p.do("Emulation.setEmulatedMedia",features=[{"name":"prefers-color-scheme","value":"dark"}]); look(p,"phone_dark"); check("fits on a phone",p.js("document.documentElement.scrollWidth")<=390)
    p.js("document.querySelector('#all').click()"); f=got/"Phone Drop.zip"
    for _ in range(100):
        time.sleep(.1)
        if f.exists(): break
    check("downloads all as one ZIP",f.exists() and sorted(zipfile.ZipFile(f).namelist())==["IMG_1.heic","look.jpg","one.pdf"] and zipfile.ZipFile(f).read("one.pdf")==blob,list(got.iterdir())); check("and they leave the page, the text stays",p.until("document.querySelectorAll('#waiting .card').length==1") and [x["name"] for x in rows() if not x["collected"]]==["hello there"],rows())
    a.page("send/file/one%20more.pdf",blob); p.until(button("Download: one more.pdf")); p.js(button("Download: one more.pdf")+".click()"); time.sleep(1.5); check("a single download",(got/"one more.pdf").exists() and (got/"one more.pdf").read_bytes()==blob and p.until("document.querySelectorAll('#waiting .card').length==1"),list(got.iterdir()))
    check("no errors on the page",not [x for x in p.said if x.startswith("ERROR")],p.said); check("real Downloads untouched",c.downloads()==real)
finally:
    for x in (b,p):
        if x: x.stop()
    a.stop(); subprocess.run(["cmd","/c","rmdir",str(mine/"Reise – हिंदी"/"in"/"loop")],capture_output=True); shutil.rmtree(mine,ignore_errors=True)
c.done("the pages")
