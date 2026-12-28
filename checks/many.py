# A thousand photos in a row, the way the Shortcut sends them: one request each. Late ones shouldn't take longer than early ones.
import common as c, http.client, json, pathlib, statistics, sys, tempfile, time
from common import check, pic
N=int(sys.argv[1]) if len(sys.argv)>1 else 1000; same=len(sys.argv)>2  # with a second word, all have the same name
notes=pathlib.Path(tempfile.mkdtemp(prefix="phonedrop_notes_"))/"messages.txt"; a=c.App(8782,"--no-clipboard","--messages",str(notes)); files=a.data/"files"; j=pic("JPEG",(1200,900)); took=[]
try:
    for n in range(N): t=time.perf_counter(); r=a.send(f"IMG_{n}",("IMG.JPG" if same else f"IMG_{n}.JPG","image/jpeg",j+str(n).encode())); took.append(time.perf_counter()-t); assert r[0]==200,r
    early,late=(statistics.median(x)*1000 for x in (took[:N//10],took[-N//10:])); print(f"{N} photos in {sum(took):.0f}s: early {early:.1f} ms, late {late:.1f} ms each, slowest {max(took)*1000:.0f} ms")
    check("late ones are as quick as early ones",late<2*early+5,(early,late)); time.sleep(2.6); m=notes.read_text().splitlines() if notes.exists() else []; check("one message for all of them",len(m)==1 and f"{N} photos are in Downloads" in m[0],m[:3])
    check("all there, whole",len(list(files.iterdir()))==N and sorted(int(f.read_bytes()[len(j):]) for f in files.iterdir())==list(range(N)))
    t=time.perf_counter(); s=a.state(); all_=time.perf_counter()-t; t=time.perf_counter(); a.req("GET","/api/state?few"); few=time.perf_counter()-t; size=(a.data/"items.json").stat().st_size
    print(f"the page's news: {len(s['items'])} in {all_*1000:.0f} ms, the newest five in {few*1000:.0f} ms; list on the disk {size/1000:.0f} KB"); check("the list keeps the newest",len(json.loads((a.data/"items.json").read_text()))==min(N,500) and s["items"][0]["name"].startswith("IMG"))
finally: a.stop(); c.shutil.rmtree(notes.parent,ignore_errors=True)
c.done("many")
