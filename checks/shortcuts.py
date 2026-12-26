# Follows the generated Shortcut step by step, the way the Shortcuts app would, against a running Phone Drop.
import common as c, hashlib, re, plistlib, json, os, time, urllib.parse, urllib.request, urllib.error
from common import check, pic, PHONE
from datetime import datetime, timedelta
HERE=c.pathlib.Path(__file__).resolve().parents[1]/"shortcuts"/"unsigned"
class Stop(Exception): pass
class File:
    def __init__(s,name,data): s.name,s.data=name,data
    def __repr__(s): return f"File({s.name})"
def text(v): return "" if v is None else "\n".join(map(text,v)) if isinstance(v,list) else v.name.rsplit(".",1)[0] if isinstance(v,File) else v.data.decode() if isinstance(v,Reply) else json.dumps(v) if isinstance(v,dict) else str(v)
class Reply:
    def __init__(s,r): s.data=r.read(); s.kind=r.headers.get("Content-Type",""); cd=r.headers.get("Content-Disposition",""); s.name=urllib.parse.unquote(cd.split("''")[-1])
def on_the_phone(p): l=p["fileLocation"]; assert (l["WFFileLocationType"],l["fileProviderDomainID"],l["relativeSubpath"])==("LocalStorage","com.apple.FileProvider.LocalStorage",""),"needs iCloud Drive"
class Phone:
    def __init__(s): s.folders=set(); s.files={}; s.photos=[]; s.saved=[]; s.clip=None; s.said=[]; s.alerts=[]; s.asked=[]; s.cancel=False; s.pick=None; s.camera=None; s.shots=[]
    def run(s,given=None,name="Phone Drop"):
        w=plistlib.loads((HERE/f"{name}.shortcut").read_bytes()); s.a=w["WFWorkflowActions"]; s.out={}; s.var={}
        assert "WFWorkflowNoInputBehavior" not in w; s.given=given; s.said=[]; s.alerts=[]; s.asked=[]
        try: s.steps(0,len(s.a))
        except Stop: pass
        return s.said
    def ref(s,v):
        t=v["Type"]
        if t=="Variable" and "Variable" in v: return s.get(v["Variable"])
        return s.given if t=="ExtensionInput" else datetime.now() if t=="CurrentDate" else s.var[v["VariableName"]] if t=="Variable" else s.out.get(v["OutputUUID"])  # nothing if that step was skipped
    def get(s,p):
        if not isinstance(p,dict): return p
        k=p.get("WFSerializationType")
        if k is None: return s.ref(p)
        if k=="WFTextTokenAttachment": return s.ref(p["Value"])
        if k=="WFTokenAttachmentParameterState": return s.get(p["Value"])
        assert k=="WFTextTokenString",k; t=p["Value"]["string"]; at=p["Value"]["attachmentsByRange"]
        assert t.count("\ufffc")==len(at)
        for r in sorted(at,key=lambda r:-int(r[1:].split(",")[0])): i=int(r[1:].split(",")[0]); assert t[i]=="\ufffc"; t=t[:i]+text(s.ref(at[r]))+t[i+1:]
        return t
    def end(s,i):
        g=s.a[i]["WFWorkflowActionParameters"]["GroupingIdentifier"]; at=[j for j in range(i,len(s.a)) if s.a[j]["WFWorkflowActionParameters"].get("GroupingIdentifier")==g]; m=[s.a[j]["WFWorkflowActionParameters"]["WFControlFlowMode"] for j in at]; assert m in([0,2],[0,1,2]),m; return at
    def steps(s,i,stop):
        while i<stop:
            a=s.a[i]; n=a["WFWorkflowActionIdentifier"].removeprefix("is.workflow.actions."); p=a["WFWorkflowActionParameters"]; r=None
            if n=="conditional":
                at=s.end(i); v=s.get(p["WFInput"]); k=p["WFCondition"]; assert set(p)=={"GroupingIdentifier","WFControlFlowMode","WFCondition","WFInput"},"a phone can lose what an If compares with"; ok={100:lambda:v not in(None,"",[]),101:lambda:v in(None,"",[])}[k]()
                mid=at[1] if len(at)==3 else at[-1]; s.steps(i+1,mid) if ok else s.steps(mid+1,at[-1]) if len(at)==3 else None; i=at[-1]+1; continue
            if n=="repeat.each":
                at=s.end(i); v=s.get(p["WFInput"]); res=[]
                for x in ([] if v is None else v if isinstance(v,list) else [v]): s.var["Repeat Item"]=x; s.last=None; s.steps(i+1,at[-1]); res.append(s.last)
                s.out[s.a[at[-1]]["WFWorkflowActionParameters"]["UUID"]]=res; i=at[-1]+1; continue
            if n=="gettext": r=s.get(p["WFTextActionText"])
            elif n=="text.match": r=re.findall(p["WFMatchTextPattern"],s.get(p["text"]))
            elif n=="geturlcomponent": r=getattr(urllib.parse.urlsplit(s.get(p["WFURL"])),{"Host":"hostname"}[p["WFURLComponent"]])
            elif n=="alert":
                s.alerts.append(text(s.get(p["WFAlertActionMessage"])))
                if s.cancel and p["WFAlertActionCancelButtonShown"]: raise Stop
            elif n=="exit": raise Stop
            elif n=="notification": s.said.append(text(s.get(p["WFNotificationActionBody"])))
            elif n=="file.createfolder": on_the_phone(p["WFFolder"]); s.folders.add(p["WFFilePath"])
            elif n=="documentpicker.open": on_the_phone(p["WFFile"]); assert p["WFGetFilePath"].split("/")[0] in s.folders; r=s.files.get(p["WFGetFilePath"]); assert r is not None or not p["WFFileErrorIfNotFound"]
            elif n=="documentpicker.save":
                v=s.get(p["WFInput"])
                on_the_phone(p["WFFolder"]); assert not p["WFAskWhereToSave"]; to=s.get(p["WFFileDestinationPath"]); assert to.split("/")[0] in s.folders and to.count("/")==1,to
                if p["WFSaveFileOverwrite"]: assert to.endswith(".txt"),"iOS adds .txt to saved text"; s.files[to]=text(v)
                else: s.saved.append((to,v.data))
            elif n=="scanbarcode": assert s.camera is not None,"nothing to scan"; r=s.camera
            elif n=="getlastscreenshot": assert p["WFGetLatestPhotoCount"]==1; r=s.shots[-1:]
            elif n=="properties.images": assert p["WFContentItemPropertyName"]=="Date Taken"; r,=[x.taken for x in s.get(p["WFInput"])]
            elif n=="format.date":
                v=s.get({**p["WFDate"],"WFSerializationType":"WFTextTokenAttachment","Value":p["WFDate"]["Value"]["attachmentsByRange"]["{0, 1}"]}); assert p["WFDateFormatStyle"]=="Custom" and p["WFDateFormat"]=="yyyy-MM-dd-HH-mm-ss"; r=v.strftime("%Y-%m-%d-%H-%M-%S")
            elif n=="choosefromlist": v=s.get(p["WFInput"]); s.asked.append((s.get(p["WFChooseFromListActionPrompt"]),v)); assert s.pick in v,(s.pick,v); r=s.pick
            elif n=="getclipboard": r=s.clip
            elif n=="setvariable": s.var[p["WFVariableName"]]=s.get(p["WFInput"])
            elif n=="setclipboard": s.clip=text(s.get(p["WFInput"]))
            elif n=="savetocameraroll": v=s.get(p["WFInput"]); assert v.kind.startswith(("image/","video/")),v.kind; s.photos.append((v.name,v.data))
            elif n=="getvalueforkey": v=s.get(p["WFInput"]); r=(v if isinstance(v,dict) else json.loads(v.data)).get(s.get(p["WFDictionaryKey"]))
            elif n=="downloadurl": r=s.web(p)
            else: raise AssertionError("unknown step "+n)
            if "UUID" in p: s.out[p["UUID"]]=r; s.last=r
            i+=1
    def web(s,p):
        u=s.get(p["WFURL"]); u=urllib.parse.quote(u,safe=":/%?=&"); body=None; h={}
        if p["WFHTTPMethod"]=="POST":
            b="B0undary"; body=b""
            for f in p["WFFormValues"]["Value"]["WFDictionaryFieldValueItems"]:
                k=s.get(f["WFKey"]); v=s.get(f["WFValue"]); x=f"--{b}\r\nContent-Disposition: form-data; name=\"{k}\""
                if f["WFItemType"]==5: v=v if isinstance(v,File) else File("Text.txt",text(v).encode()); x+=f'; filename="{v.name}"\r\nContent-Type: {"text/plain" if v.name.endswith("txt") else "image/jpeg"}'; d=v.data
                else: d=text(v).encode()
                body+=x.encode()+b"\r\n\r\n"+d+b"\r\n"
            body+=f"--{b}--\r\n".encode(); h={"Content-Type":f"multipart/form-data; boundary={b}"}
        try: return Reply(urllib.request.urlopen(urllib.request.Request(u,body,h),timeout=30))
        except urllib.error.HTTPError as e: return Reply(e)
if __name__=="__main__":
    check("the signed Shortcut is made from this one",hashlib.sha256((HERE/"Phone Drop.shortcut").read_bytes()).hexdigest()==(HERE.parent/"signed-from.txt").read_text().strip())
    check("and so is the one behind the iCloud link",not (HERE.parent/"link.txt").read_text().strip() or (HERE.parent/"link-from.txt").read_text()==(HERE.parent/"signed-from.txt").read_text())
    check("no If compares with a text",all(p.get("WFCondition",100) in(100,101) and not any(k.startswith(("WFConditionalActionString","WFNumberValue","WFEnumeration","WFDate","WFConditions")) for k in p) for p in (x["WFWorkflowActionParameters"] for x in plistlib.loads((HERE/"Phone Drop.shortcut").read_bytes())["WFWorkflowActions"] if x["WFWorkflowActionIdentifier"].endswith("conditional"))))
    a=c.App(8789,"--no-clipboard"); f=Phone()
    try:
        home=f"http://{PHONE}:{a.port}/{a.key}/"; link="phonedrop:"+home; name=a.state()["name"]; j=pic("JPEG")
        f.clip="hello"; f.cancel=True; f.run(); check("first run: explains, and cancel sends nothing",len(f.alerts)==1 and "scan the code" in f.alerts[0] and a.items()==[] and f.files=={},f.alerts)
        f.cancel=False; f.camera="http://127.0.0.2:%d/wrongkey/"%a.port; f.run(); check("wrong code isn't kept",f.files=={} and "wasn't the code" in f.alerts[-1],f.alerts)
        code=a.code(); f.camera=f"http://{PHONE}:{a.port}/{code}/"; s=f.run(); own=f.files.get("Phone Drop/Laptop address.txt",""); check("first run: scanning links it, with an address of its own",own.startswith(f"http://{PHONE}:{a.port}/") and own.endswith("/") and code not in own and a.key not in own and s==[f"Linked to {name}. Copy something and run Phone Drop to send it."] and a.items()==[] and len(a.state()["phones"])==2,(s,own))
        f.camera=None; f.files={}; f.cancel=True; f.run(link); check("link button asks first, cancel keeps it unlinked",f.files=={} and PHONE in f.alerts[0],f.alerts); f.cancel=False
        s=f.run(link); check("link button works",f.files.get("Phone Drop/Laptop address.txt")==home and s[0].startswith("Linked to") and a.items()==[],s)
        s=f.run(); check("run: sends copied text",s==["The text is ready to paste."] and a.items()[0]["text"]=="hello" and not f.asked,s)
        s=f.run([File("IMG_1.JPG",j),File("IMG_2.JPG",j+b"2")]); check("share: two photos",s==["IMG_1.JPG is in Downloads.\nIMG_2.JPG is in Downloads."] and (a.data/"files"/"IMG_2.JPG").read_bytes()==j+b"2",s)
        f.clip=None; s=f.run(); check("nothing copied",s==["Nothing to send. Copy something first."],s)
        pdf=os.urandom(90000); a.page("send/text","from the laptop ✓".encode()); a.page("send/file/pic.jpg",j); a.page("send/file/"+urllib.parse.quote("A & B.pdf"),pdf)
        n=len(a.items()); s=f.run([File("IMG_3.JPG",j)]); check("share: never asks, even with things waiting",not f.asked and s==["IMG_3.JPG is in Downloads."] and len(a.items())==n+1,(f.asked,s))
        f.clip="mine"; f.pick="Send what I copied"; s=f.run(); check("asks, and can still send",f.asked==[("A & B.pdf and 2 more are waiting on the laptop.",["Get it","Send what I copied"])] and s==["The text is ready to paste."] and a.items()[0]["text"]=="mine" and f.clip=="mine" and not any(x["collected"] for x in a.state()["waiting"]),(f.asked,s))
        n=len(a.items()); f.pick="Get it"; s=f.run(); check("get: text, photo and file arrive",f.clip=="from the laptop ✓" and f.photos==[("pic.jpg",j)] and f.saved==[("Phone Drop/A & B.pdf",pdf)] and len(a.items())==n,(f.clip,len(f.photos))); check("and it says so",s==["The text is ready to paste. Added 1 item to Photos. Saved 1 file in the Phone Drop folder in Files."],s)
        time.sleep(.2); check("laptop shows them as collected",all(x["collected"] for x in a.state()["waiting"])); f.run(); check("doesn't ask again",not f.asked,f.asked)
        def shoot(name,ago=5): x=File(name,pic("PNG")+name.encode()); x.taken=datetime.now()-timedelta(seconds=ago); f.shots.append(x); return x
        f.clip="copied"; shoot("OLD.PNG",300); s=f.run(); check("old screenshot is left alone",s==["The text is ready to paste."],s)
        x=shoot("IMG_10.PNG",60); s=f.run(); check("fresh screenshot goes by itself",s==["IMG_10.PNG is in Downloads."] and (a.data/"files"/"IMG_10.PNG").read_bytes()==x.data and not f.asked,s)
        s=f.run(); check("running again sends what was copied",s==["The text is ready to paste."] and a.items()[0]["text"]=="copied",s)
        shoot("IMG_11.PNG",40); s=f.run(); check("so does the next screenshot",s==["IMG_11.PNG is in Downloads."],s)
        shoot("IMG_12.PNG",20); f.clip=None; s=f.run([File("IMG_5.JPG",j)]); check("share: sends only what was shared",s==["IMG_5.JPG is in Downloads."],s)
        a.page("send/text",b"for the phone"); f.pick="Get it"; s=f.run(); check("with something waiting: asks, screenshot is a choice",f.asked==[("Text is waiting on the laptop.",["Get it","Send the screenshot","Send what I copied"])] and f.clip=="for the phone",f.asked)
        time.sleep(.2); s=f.run(); check("and the screenshot can still go after that",s==["IMG_12.PNG is in Downloads."],s)
        a.page("send/text",b"more"); x=shoot("IMG_13.PNG",0); f.pick="Send the screenshot"; s=f.run(); check("picked from the list",s==["IMG_13.PNG is in Downloads."] and len(f.asked)==1,s); f.pick="Get it"; f.run(); time.sleep(.2); f.shots=[]
        s=f.run(); check("no screenshots at all",s==["The text is ready to paste."],s)
        ask=lambda now,shot: json.loads(a.phone("GET","waiting?now="+urllib.parse.quote(now)+"&screenshot="+urllib.parse.quote(shot))[1])["pick"]=="Send the screenshot"; n="2026-12-26-18-40-05"
        check("fresh means two minutes",ask(n,"2026-12-26-18-38-05") and not ask(n,"2026-12-26-18-38-04") and not ask(n,"2026-12-26-18-40-06")); check("times with AM and PM",ask("2026-12-26-6 PM-40-05","2026-12-26-6 PM-40-01")); check("nonsense isn't fresh",not ask(n,"") and not ask("","") and not ask("👋","\0"))
        a.page("unlink/"+a.state()["phones"][0]["id"]); s=f.run([File("IMG_4.JPG",j)]); check("once removed, sharing says what to do",s==["This address doesn't work any more. Open Phone Drop on the laptop and scan its code to get a new one."],s)
        f.camera=f"http://{PHONE}:{a.port}/{a.code()}/"; s=f.run(); f.clip="back"; check("and running it scans the code",f.alerts[0].startswith("This phone isn't linked any more. Open Phone Drop") and f.files["Phone Drop/Laptop address.txt"]!=home and s[0].startswith("Linked to"),(f.alerts,s)); s=f.run(); check("then it works again",a.items()[0]["text"]=="back",s)
    finally: a.stop()
    c.done("the Shortcut, followed step by step")
