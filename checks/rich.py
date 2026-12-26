import common as c, pathlib
from common import check, pic
a=c.App(8791,"--no-clipboard"); f=a.data/"files"; N="Clipboard 22 Dec 2026 at 21.39"; O="application/octet-stream"
real=(pathlib.Path.home()/"Downloads"/N).read_bytes(); last=lambda: a.items()[0]
try:
    a.send("text from photo\nline 2",(N,O,real)); check("your actual file arrives as text",last().get("text")=="text from photo\nline 2",last())
    a.send("rtf text",(N,O,rb"{\rtf1 rtf text}")); check("RTF without extension",last().get("text")=="rtf text",last())
    a.send("web text",(N+".html","text/html",b"<b>web text</b>")); check("copied web text",last().get("text")=="web text",last())
    a.send("",(N,O,"plain ünï".encode())); print("no text field, unknown type arrives as:",last()["kind"])
    a.send("",(N,"text/plain","plain ünï".encode())); check("plain clipboard text",last().get("text")=="plain ünï",last())
    a.send("\ufffc",(N,O,real)); check("picture only: file kept",last()["kind"]=="file" and last()["name"]==N+" (2)",last())
    a.send("\ufffc",(N,O,real)); check("second name keeps the time",last()["name"]==N+" (3)",last())
    a.send("image",(N,"image/png",pic("PNG"))); check("copied image without extension",last()["kind"]=="image" and last()["name"]==N+".png",last())
    a.send("page",("site.html","text/html",b"<b>")); check("shared web file stays a file",last()["name"]=="site.html",last())
    a.send("name",("movie.3gp","video/3gpp",b"\0\0\0\x14ftyp3gp4"+b"x"*99)); check(".3gp keeps its extension",last()["name"]=="movie.3gp",last())
finally: a.stop()
c.done("rich")
