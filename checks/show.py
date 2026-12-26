import common as c, time
from common import check, pic
a=c.App(8793,"--no-clipboard")
ps=lambda x: c.subprocess.run(["powershell","-NoProfile","-Command",x],capture_output=True,text=True).stdout.strip()
try:
    a.send("",("show me, please.png","image/png",pic("PNG"))); i=a.items()[0]; a.page("show/"+i["id"])
    want="show me, please.png"; r=""
    for _ in range(10):
        time.sleep(1); r=ps("(New-Object -ComObject Shell.Application).Windows() | % { $w=$_; $s=@($w.Document.SelectedItems() | % { $_.Path }); \"$($w.LocationURL) => $s\"; if($s -like '*show me, please.png'){ $w.Quit() } }")
        if want in r: break
    check("Show in folder selects the file",want in r,r)
finally: a.stop()
c.done("show in folder")
