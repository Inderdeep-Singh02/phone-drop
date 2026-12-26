import common as c, os
from common import check
a=c.App(8788,"--no-clipboard"); f=a.data/"files"
kinds={"report.pdf":"application/pdf","letter.docx":"application/vnd.openxmlformats-officedocument.wordprocessingml.document","old.doc":"application/msword","sheet.xlsx":"application/octet-stream","deck.pptx":"","table.csv":"text/csv","notes.md":"text/markdown","essay.pages":"","pack.zip":"application/zip","song.m4a":"audio/mp4","data.json":"application/json","हिंदी नोट.pdf":"application/pdf"}
try:
    for n,t in kinds.items():
        d=(b"a,b\r\n1,2\r\n" if n.endswith(("csv","md","json")) else b"PK\3\4"+os.urandom(5000)); st,m,_=a.send("text version of it",(n,t or "application/octet-stream",d)); i=a.items()[0]
        check(f"{n} saved unchanged",st==200 and i["kind"]=="file" and i["name"]==n and (f/n).read_bytes()==d,(st,m,i))
    a.send("shopping: milk",("list.txt","text/plain",b"shopping: milk")); i=a.items()[0]; print("small .txt arrives as:",i["kind"],repr(i.get("text")))
    a.send("",("huge.txt","text/plain",b"x"*2_000_000)); print("2 MB .txt arrives as:",a.items()[0]["kind"])
finally: a.stop()
c.done("docs")
