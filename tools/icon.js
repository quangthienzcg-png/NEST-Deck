// Vẽ icon ứng dụng (lưới chấm của NEST, các chấm sáng xếp thành chữ D) ra PNG + ICO, không cần thư viện.
const fs=require('fs'),z=require('zlib'),path=require('path');
const crcT=[...Array(256)].map((_,n)=>{for(let k=0;k<8;k++)n=n&1?0xedb88320^(n>>>1):n>>>1;return n>>>0});
const crc=b=>{let c=~0;for(const x of b)c=crcT[(c^x)&255]^(c>>>8);return ~c>>>0};
const chunk=(t,d)=>{const l=Buffer.alloc(4);l.writeUInt32BE(d.length);const b=Buffer.concat([Buffer.from(t),d]);const c=Buffer.alloc(4);c.writeUInt32BE(crc(b));return Buffer.concat([l,b,c])};
function px(x,y){ // toạ độ 0..1
  const r=.23,qx=Math.abs(x-.5)-.5+r,qy=Math.abs(y-.5)-.5+r;
  if(Math.hypot(Math.max(qx,0),Math.max(qy,0))+Math.min(Math.max(qx,qy),0)>r)return[0,0,0,0];
  for(let i=0;i<9;i++)if(Math.hypot(x-(.25+.25*(i%3)),y-(.25+.25*(i/3|0)))<.09)return[2,4,8].includes(i)?[104,97,96,255]:[255,255,255,255];
  return[24,23,21,255];}
function png(n){const S=4,raw=Buffer.alloc((n*4+1)*n);for(let y=0;y<n;y++)for(let x=0;x<n;x++){let s=[0,0,0,0];for(let j=0;j<S;j++)for(let i=0;i<S;i++){const p=px((x+(i+.5)/S)/n,(y+(j+.5)/S)/n);for(let k=0;k<3;k++)s[k]+=p[k]*p[3];s[3]+=p[3]}const o=y*(n*4+1)+1+x*4;for(let k=0;k<3;k++)raw[o+k]=s[3]?s[k]/s[3]:0;raw[o+3]=s[3]/S/S}
 const h=Buffer.alloc(13);h.writeUInt32BE(n,0);h.writeUInt32BE(n,4);h[8]=8;h[9]=6;return Buffer.concat([Buffer.from([137,80,78,71,13,10,26,10]),chunk('IHDR',h),chunk('IDAT',z.deflateSync(raw)),chunk('IEND',Buffer.alloc(0))])}
const dir=path.join(__dirname,'..','icons');fs.writeFileSync(path.join(dir,'icon.png'),png(256));
const sz=[16,24,32,48,64,256],im=sz.map(png);let off=6+16*sz.length;const hd=Buffer.alloc(off);hd.writeUInt16LE(1,2);hd.writeUInt16LE(sz.length,4);
im.forEach((b,i)=>{const o=6+16*i;hd[o]=hd[o+1]=sz[i]%256;hd.writeUInt16LE(1,o+4);hd.writeUInt16LE(32,o+6);hd.writeUInt32LE(b.length,o+8);hd.writeUInt32LE(off,o+12);off+=b.length});
fs.writeFileSync(path.join(dir,'icon.ico'),Buffer.concat([hd,...im]));
