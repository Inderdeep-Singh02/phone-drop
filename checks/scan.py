# Reads the code on the laptop's page the way a camera would: https://www.nayuki.io/page/creating-a-qr-code-step-by-step backwards.
import re
SPLIT = {"L": [(19,1),(34,1),(55,1),(80,1),(108,1),(136,2)], "M": [(16,1),(28,1),(44,1),(64,2),(86,2),(108,4)],
         "Q": [(13,1),(22,1),(34,2),(48,2),(62,4),(76,4)], "H": [(9,1),(16,1),(26,2),(36,4),(46,4),(60,4)]}
MASKS = [lambda x,y:(x+y)%2, lambda x,y:y%2, lambda x,y:x%3, lambda x,y:(x+y)%3, lambda x,y:(x//3+y//2)%2,
         lambda x,y:x*y%2+x*y%3, lambda x,y:(x*y%2+x*y%3)%2, lambda x,y:((x+y)%2+x*y%3)%2]
def scan(svg):
    size=int(re.search(r"viewBox='-4 -4 (\d+)",svg)[1])-8; dark={(int(x),int(y)) for x,y in re.findall(r"M(\d+) (\d+)h1v1",svg)}; version=(size-17)//4
    about=sum(((14-i,8) in dark)<<(i-10) for i in range(10,15))^0b10101; level="MLHQ"[about>>3]; mask=MASKS[about&7]
    def fixed(x,y): return x<9 and y<9 or x>=size-8 and y<9 or x<9 and y>=size-8 or 6 in(x,y) or version>1 and abs(x-size+7)<3 and abs(y-size+7)<3
    bits=[]; right=size-1
    while right>0:
        if right==6: right=5
        for down in range(size):
            for x in (right,right-1):
                y=down if (right+1)&2 else size-1-down
                if not fixed(x,y): bits.append(((x,y) in dark)^(mask(x,y)==0))
        right-=2
    words=[int("".join(map(str,map(int,bits[i:i+8]))),2) for i in range(0,len(bits)//8*8,8)]
    total,blocks=SPLIT[level][version-1]; sizes=[total//blocks+(b>=blocks-total%blocks) for b in range(blocks)]; parts=[[] for _ in sizes]; at=iter(words)
    for n in range(max(sizes)):
        for part,length in zip(parts,sizes):
            if n<length: part.append(next(at))
    data="".join(f"{w:08b}" for part in parts for w in part); assert data[:4]=="0100",data[:4]; length=int(data[4:12],2)
    return bytes(int(data[12+8*i:20+8*i],2) for i in range(length)).decode()
