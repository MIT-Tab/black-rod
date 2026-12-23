/* APDA Christmas decorations. Dec 23, 2026 through Jan 1, 2027 ET. */
(() => {
"use strict";
const rotation="ABECECDCAA";
const DAYS=[["Dec 23","A",[["bells"],["canes"],["mittens"],["globes"],["candles"]]],["Dec 24","B",[["stocking"],["sleigh"],["chimney"],["deer"],["window"]]],["Dec 25","E",[["tree"],["partridge"],["santa"],["snowglobe"],["wreath"]]],["Dec 26","C",[["lovebirds"],["letter"],["boxing"],["doveBranch"],["doveBall"]]],["Dec 27","E",[["basket"],["tricolor"],["barn"],["henNest"],["henMedal"]]],["Dec 28","C",[["robins"],["cuckoo"],["harmony"],["phone"],["blues"]]],["Dec 29","D",[["together"],["ringBox"],["ringBow"],["ringTree"],["halo"]]],["Dec 30","C",[["eggs"],["flight"],["pond"],["eggBasket"],["goslings"]]],["Dec 31","A",[["clock"],["ball"],["finalPage"],["horns"],["swans"]]],["Jan 1","A",[["year"],["balloons"],["newPage"],["sunrise"],["marquee"]]]];
const choices="ABCDE", proposed=DAYS.map(d=>d[1]).join("");
const leagueZone="America/New_York";
const dateID=i=>i===9?"2027-01-01":"2026-12-"+String(i+23);
const validCode=s=>typeof s==="string"&&/^[A-E]{10}$/.test(s);
const dayFor=now=>{
 const date=new Intl.DateTimeFormat("en-US",{timeZone:leagueZone,year:"numeric",month:"2-digit",day:"2-digit"}).formatToParts(now);
 const field=k=>date.find(part=>part.type===k).value;
 const iso=field("year")+"-"+field("month")+"-"+field("day");
 return DAYS.findIndex((_,i)=>dateID(i)===iso)
};
const findDesign=(index,code)=>DAYS[index]?.[2][choices.indexOf(code[index])]||null;
const designFor=(now,code=proposed)=>validCode(code)?findDesign(dayFor(now),code):null;
const layersThrough=(index,code=proposed)=>index>=0&&index<DAYS.length&&validCode(code)?DAYS.slice(0,index+1).map((_,i)=>findDesign(i,code)[0]):[];
const layersFor=(now,code=proposed)=>layersThrough(dayFor(now),code);

/* Hand-drawn decorations. Each ornament uses a 100 by 90 coordinate system
   with the hanger at (0,0). Generate only the selected ornaments. */
const n=x=>Math.round(x*100)/100;
const times=(count,fn)=>Array.from({length:count},(_,i)=>fn(i)).join("");
const group=(x,y,item,a=0,s=1,v=s)=>`<g transform="translate(${n(x)} ${n(y)}) rotate(${n(a)}) scale(${n(s)} ${n(v)})">${item}</g>`;
const alpha=(v,item)=>`<g opacity="${n(v)}">${item}</g>`;
const edge=(c,w)=>c?` stroke="${c}" stroke-width="${w}"`:"";
const p=(d,f,c,w=1)=>`<path d="${d}" fill="${f}"${edge(c,w)}/>`;
const l=(d,c,w=1)=>p(d,"none",c,w);
const o=(x,y,r,f,c,w=1)=>`<circle cx="${n(x)}" cy="${n(y)}" r="${n(r)}" fill="${f}"${edge(c,w)}/>`;
const el=(x,y,rx,ry,f,c,w=1)=>`<ellipse cx="${n(x)}" cy="${n(y)}" rx="${n(rx)}" ry="${n(ry)}" fill="${f}"${edge(c,w)}/>`;
const box=(x,y,w,h,f,r=0,c,b=1)=>`<rect x="${n(x)}" y="${n(y)}" width="${n(w)}" height="${n(h)}" rx="${r}" fill="${f}"${edge(c,b)}/>`;
const randomSeries=seed=>()=>{seed=seed*16807%2147483647;return seed/2147483647};

const red="#ca3541",ruby="#942539",gold="#d79925",honey="#925624",light="#ffe4a1",milk="#fffcf1",pine="#267453",fir="#115344",night="#163553",ice="#99babc",blue="#356991",brown="#81432c";
const brass=gold,velvet=ruby,glass=red,jade=pine,frost=ice;
const ref=key=>({r:red,h:gold,e:pine,b:blue,glow1:"#fce6ae"})[key]||gold;
function use(name,x,y,a=0,s=1,t=s){
 const stem=l("M0 0Q12 1 30 -2",fir,1.6)+times(7,i=>group(3.45*i,-i*.16,l("M0 0L8 -6M0 .2L9 5",i%2?fir:pine,2),-3,1-i*.042));
 return group(x,y,stem,a,s,t)
}
function star(x,y,r,f=gold,count=5,a=0){
 const points=times(count*2,i=>{let angle=i*Math.PI/count-Math.PI/2,size=r*(i%2?(count===4?.21:.45):1);return (i?"L":"M")+n(Math.cos(angle)*size)+" "+n(Math.sin(angle)*size)});
 return group(x,y,p(points+"Z",f),a)
}
const flake=(x,y,r,c=milk)=>group(x,y,times(6,i=>group(0,0,l("M0 0V-8M-2 -6L0 -4L2 -6",c,1.15),i*60)),0,r/8);

function bow(x=0,y=0,s=1,a=0){
 const side=p("M2 3L9 23L13 18L20 19L6 1Z",ruby)+p("M1 0Q11 -12 21 -10C29 -7 28 9 20 9Q8 8 1 2Z",red)+p("M5 1Q19 -3 23 2Q23 10 5 1Z",ruby)+l("M7 -3Q17 -10 22 -7","#ed6b50",1.8);
 return group(x,y,side+group(0,0,side,0,-1,1)+box(-4.8,-5,9.6,11,red,3,ruby,1.1),a,s)
}
function holly(x,y,s=1,a=0){
 const leaf=p("M0 0Q8 -3 9 -10Q15 -6 22 -12Q25 -6 36 -7Q37 -2 45 0Q37 2 36 7Q25 6 22 12Q15 6 9 10Q8 3 0 0","#15794f")+p("M0 0H45Q37 2 36 7Q25 6 22 12Q15 6 9 10Q8 3 0 0",fir)+l("M2 0H35M17 0L23 -5","#78ae57",1.4);
 return group(x,y,group(0,0,leaf,-27)+group(-2,0,leaf,207)+group(2,0,leaf,15,.71)+group(-2,0,leaf,162,.71)+o(-6,-3,5.6,glass)+o(5,-5,5.8,glass)+o(0,4,6.6,glass),a,s)
}
function cap(x,y,s=1){
 return group(x,y,o(0,-4,3.8,"none",gold,1.7)+box(-7,-2,14,7,brass,1.3)+l("M-5 3V0M-2 3V0M1 3V0M4 3V0",honey,.9),0,s)
}
function gift(x,y,s=1,col=red,ribbon=brass,angle=0){
 return group(x,y,box(-20,1,40,29,col,2)+alpha(.22,p("M-20 2H20V7H-20ZM9 4H20V30H9",night))+times(5,i=>l(`M${i*7-15} 9l-4 7M${i*7-13} 20l-4 7`,milk,.8)).replace(/^(.+)$/,a=>alpha(.42,a))+box(-22,-3,44,8,col,1.7)+box(-3.8,-3,7.6,33,ribbon,.8)+l("M0 -4Q-18 -6 -12 -13Q-4 -16 0 -4Q8 -17 13 -11Q19 -5 0 -4",ribbon,3.4),angle,s)
}

function bell(x,y,s,a,front=false){
 const outline="#734225",brass=front?"#ffca52":"#e6a834";
 const mouth=el(0,18,21,6,outline)+o(0,21,5.8,brass,outline,1.35);
 const metal=p("M-21 18C-12 7 -19 -15 0 -16C18 -16 12 8 21 18Q0 11 -21 18Z",brass,outline,1.5)+
  p("M3 -15C17 -12 11 4 20 17L12 15Q10 -9 3 -15Z",gold)+
  l("M-11 -3Q-9 -12 -3 -12M-13 10Q-3 8 14 10",milk,1.6)+
  l("M-16 12Q0 9 16 12",outline,1.7)+l("M-20 18Q0 12 20 18",brass,2.7);
 const label=front?ink(0,6,"APDA",23,8.5,"#503222"):star(0,0,7.5,"#764123",6)+star(0,0,3.4,light);
 return group(x,y,o(0,-17,4,"none",outline,2.5)+mouth+metal+label,a,s)
}
function glassBall(x,y,s=1,color="r",a=0){
 return group(x,y,cap(0,-23,.9)+o(0,0,22,ref(color),gold,.65)+l("M-17 -10Q-10 -20 0 -18",milk,2.2)+alpha(.9,flake(1,1,12,light))+times(6,i=>o(-15+6*i,12+Math.sin(i*.62)*2,1.05,light)),a,s)
}
function candle(x,y,s=1){
 return group(x,y,o(0,-10,12,ref("glow1"))+p("M0 0Q-10 -3 -4 -14L0 -23Q13 -3 0 0","#f9942e")+p("M0 -1Q-6 -4 0 -15Q8 -5 0 -1","#fff8a4")+l("M0 2V-3",brown,1.4)+box(-9,0,18,38,light,2)+box(4,0,5,38,"#dec392",1)+p("M-9 1Q-3 4 -2 0Q7 -1 9 1V12Q6 17 4 7Q1 4 -2 8Q-6 14 -8 4Z",milk),0,s)
}
function firstNight(id){
 if(id==="bells")return bell(17,40,.94,-29)+bell(-13,46,1.16,17,true)+bow(0,14,1.12,-7);
 if(id==="canes"){
  const cane=l("M-15 65V14Q-15 0 -3 0Q9 0 9 15","#a5142b",12)+l("M-15 65V14Q-15 0 -3 0Q9 0 9 15",milk,10)+'<path d="M-15 65V14Q-15 0 -3 0Q9 0 9 15" fill="none" stroke="#df2135" stroke-width="10" stroke-dasharray="6 6" stroke-linecap="butt"/>';
  return group(-10,12,cane,-31)+group(10,12,cane,31,-1,1)+bow(0,47,.86)
 }
 if(id==="mittens"){
  const mitten=p("M-13 2H13Q24 13 21 22Q18 26 13 23Q14 42 0 43Q-14 43 -14 30Z",red,ruby,1.2)+box(-15,-2,30,10,milk,3)+flake(0,23,10,milk)+l("M-11 34Q0 37 11 34",milk,1.3);
  return l("M-17 27Q-14 10 0 6Q17 9 16 26",gold,2.2)+group(-15,24,mitten,14)+group(15,28,mitten,-13,-1,1)+bow(0,10,.52)
 }
 if(id==="globes")return l("M0 6L-19 22M0 6L20 30",gold,1.3)+glassBall(-19,39,.94,"r",-12)+glassBall(19,51,1.04,"b",12)+bow(0,12,.74);
 return candle(-13,34,1.01)+candle(13,43,.76)+holly(0,72,.91)+bow(0,72,.61)
}
function santaFace(x,y,s=1){
 const hat=p("M-29 -14C-25 -37 -7 -44 15 -35Q31 -29 36 -8Q26 -18 19 -12L19 -7Z",velvet,ruby,1.1)+p("M0 -35Q17 -31 23 -22L12 -24Z",ruby)+o(35,-8,7.6,milk)+box(-29,-19,54,12,milk,6,ice,1.1);
 const beard=p("M-24 -5Q-37 -1 -28 9Q-34 20 -22 21Q-23 32 -10 30Q-3 42 7 34Q18 36 19 27Q34 25 27 13Q35 8 24 -6Z",milk,"#c0d8df",1.2);
 const cheeks=el(0,-1,22,17,"#f5b782")+el(-15,4,5,3,"#e9876b")+el(15,4,5,3,"#e9876b")+o(-9,-2,2.1,night)+o(9,-2,2.1,night)+l("M-14 -6Q-10 -9 -6 -7M6 -7Q10 -9 14 -6",milk,2.5);
 return group(x,y,beard+cheeks+el(0,14,6,5,"#942139")+l("M-3 16Q0 19 3 16","#f7998b",1.8)+p("M0 6Q-7 -1 -20 11Q-10 18 0 10Q12 18 21 10Q8 0 0 6",milk)+el(0,4,6,4.5,"#ee8663")+l("M-11 24Q-7 30 -2 28M13 20Q11 26 6 25","#cadce3",1.4)+hat,0,s)
}
function moon(x,y,s=1){
 return group(x,y,o(0,0,34,"#ffdd7e",light,1.3)+o(1,-1,31,"#fff1bc")+alpha(.35,o(-17,5,5,"#f1c87f")+o(-14,-3,2.8,"#edbb68")+o(14,-16,5.5,"#edbb68")+o(20,-5,2.8,"#edbb68")+o(5,22,3.8,"#edbb68")),0,s)
}
function deerHead(x,y,s=1){
 const antler=l("M-10 -12Q-28 -24 -21 -39M-21 -25L-30 -30L-31 -36M-23 -30L-15 -36","#e4a355",4.4);
 return group(x,y,antler+group(0,0,antler,0,-1,1)+p("M-11 -12Q-23 -29 -34 -20Q-30 -7 -15 -7M11 -12Q23 -29 34 -20Q30 -7 15 -7","#c98655")+l("M-29 -18L-21 -14M29 -18L21 -14","#f2b991",3)+p("M-17 -10Q-15 -24 0 -20Q17 -21 18 -10L21 7Q19 25 0 26Q-20 26 -21 8Z","#b66a37")+p("M-5 -17L0 -12L5 -17L3 -7L0 -4L-3 -9Z","#eab77c")+o(-9,-2,4,milk)+o(9,-2,4,milk)+o(-9,-2,2.7,night)+o(9,-2,2.7,night)+el(0,14,15,11,"#f8cf95")+l("M-5 16Q0 21 5 16",brown,1.7)+o(0,8,7.3,glass)+o(-2,5,1.8,milk)+p("M-16 21Q0 27 16 21L13 30Q0 34 -13 30Z",red)+o(0,32,5.4,brass),0,s)
}
function stocking(x,y,a=0,s=1){
 const wool=p("M-15 0H16V33Q16 47 5 50L-15 59C-36 64 -42 41 -28 35L-15 29Z",red,ruby,1.4);
 return group(x,y,wool+p("M16 28Q5 29 3 39Q3 47 8 49Q18 44 16 28M-27 35Q-15 41 -17 59Q-34 61 -35 48Q-36 40 -27 35",milk)+l("M-14 12H15M-14 17H15M-16 32L1 44",milk,2.5)+flake(-1,26,7,milk)+box(-19,-3,38,13,milk,3,"#c2dbe6",1.2)+holly(-7,4,.36,-10),a,s)
}
function eve(id){
 if(id==="stocking")return l("M0 0L-11 24",gold,1.8)+group(0,0,l("M4 29L13 10Q18 -1 24 11",milk,6)+l("M5 24L10 24M10 14L15 15M17 6L18 10",red,3))+gift(-7,14,.62,pine,brass,-15)+stocking(0,26,10,1);
 if(id==="sleigh"){
  const body=p("M-44 47L-20 53Q-8 57 -2 49Q-5 66 -31 62Q-39 60 -44 47Z",red,"#8a1725",1.1)+l("M-46 47Q-3 62 -2 48M-36 62L-36 68M-14 62V67M-47 66Q-14 74 1 61Q7 53 0 55",brass,2.6);
  const beast=p("M7 40Q7 33 17 32L25 30Q28 18 33 18L40 22Q46 23 44 27L35 28L32 36L41 36L46 41H42L38 39L32 41L36 47H32L23 39H15L9 49H4L9 39L3 43L-1 51L-5 50L1 39L6 37L1 30Q7 31 7 34Z",brown)+l("M33 20L28 13L28 7M29 14L23 13L22 9M29 16L34 9",brown,2.2)+o(44,24,2.7,red)+o(35,22,1.45,milk)+l("M25 29L34 33",red,2.6)+o(30,31,1.6,gold);
  return moon(-2,42,1.05)+l("M-7 49Q15 54 30 30",honey,1.2)+p("M-45 48Q-49 33 -36 35Q-23 39 -25 53Z","#38704b")+santaFace(-21,40,.4)+body+group(0,2,beast,-6)+star(-36,18,5,light,4)+star(35,54,4,light,4)
 }
 if(id==="chimney"){
  const brick=box(-22,42,44,37,"#ac3730",1)+l("M-22 54H22M-22 63H22M-22 72H22M0 54V63M-12 64V72M9 64V72M0 72V78","#e68b66",2)+box(-28,36,56,12,red,2)+p("M-29 41Q-34 31 -23 33Q-19 22 -5 32Q10 26 17 31Q33 29 29 41Q21 37 19 47Q15 51 14 40L-12 40Q-17 51 -22 42Z",milk);
  const boot=box(-5,10,14,27,red,4)+p("M-5 13V1Q-12 -11 -19 -4Q-26 7 -15 8L-6 14Z",night,"#7390aa",.8)+box(-6,3,15,14,night,2)+box(-9,14,20,6,milk,2);
  return group(-15,11,boot,-12)+group(16,9,boot,13,-1,1)+brick+holly(2,57,.36)
 }
 if(id==="deer")return deerHead(0,45,1.06)+star(-32,49,5,light,4);
 return p("M-29 72V20Q0 -6 29 20V72Z","#37638a",brass,4)+l("M0 10V72M-28 32H28","#ecb758",3)+candle(0,41,.85)+box(-34,70,68,7,brass,1.5)+p("M-34 70Q-36 63 -25 65Q-18 61 -11 66Q2 65 13 65Q32 60 34 70Z",milk)+holly(0,72,.65)
}
function evergreen(x,y,s=1){
 let b=box(-5,55,10,14,brown);
 for(let i=2;i>=0;i--){
  const k=.67+.19*i;
  b+=group(0,i*13,p("M0 0L-28 34Q-17 35 -14 33L-18 39Q-8 39 0 36Q7 41 17 39L14 34Q20 35 28 33Z",jade,"#053d36",1.1)+l("M-23 30Q0 39 22 28",light,1.4)+times(5,j=>o(-20+j*9.9,31+3*Math.sin(j*.85),2.4,[red,gold,"#93cfff","#fff8c0","#fb5944"][(j+i)%5],"#14382d",.52)),0,k)
 }
 return group(x,y,b+star(0,4,12,"#f8b028")+star(0,3,8.2,light)+star(0,3,3.9,milk,4),0,s)
}
function pear(x,y,s){
 return group(x,y,p("M0 -7C6 -8 4 -3 7 1Q12 11 0 11Q-12 11 -7 1Q-4 -8 0 -7Z",ref("h"))+l("M0 -6L-2 -11",brown,1.5)+p("M-1 -9Q3 -16 8 -11Q6 -6 -1 -9",pine)+el(-4,4,1,2.5,light),0,s)
}
function morning(id){
 if(id==="tree"){
  const books=box(-27,61,51,9,"#81293a",2)+box(-25,63,46,5,light,1)+box(-17,70,47,9,night,2)+box(-14,72,41,5,milk,1)+l("M-18 63V70M20 72V76",gold,2.6);
  return evergreen(0,10,.85)+books+gift(-25,65,.48,red)+gift(24,60,.56,pine)+bow(1,43,.42,2)
 }
 if(id==="santa")return santaFace(0,44,1.05)+holly(-19,31,.33,15);
 if(id==="snowglobe")return o(0,38,33,"#3176a1","#ecfaff",2.3)+times(17,i=>o(23*Math.sin(i*3),38+17*Math.cos(i*2.2),i%2?1.3:.85,milk))+p("M-27 54Q-5 46 27 54Q0 85 -27 54",milk)+evergreen(0,17,.58)+l("M-24 31Q-19 14 -5 13",milk,3)+p("M-19 65H19L26 80H-26Z",velvet,gold,1.3)+box(-17,69,34,6,brass,2);
 if(id==="wreath")return o(0,42,29,"none",fir,13)+times(18,i=>group(0,42,use("sprig",-8,-30,20,.67)+o(-7,-25,2.5,i%3?glass:brass),i*20))+star(0,41,19,brass)+star(0,41,10,light)+bow(0,65,.78);
 return box(-4,51,8,26,brown)+o(0,33,26,pine)+o(-18,45,18,fir)+o(17,40,19,"#15694d")+l("M0 70V40M0 55L22 38M0 49L-13 27",brown,3.3)+pear(-20,30,.8)+pear(12,18,.72)+pear(23,42,.9)+pear(-15,56,.72)+group(2,38,birdShape("hen",brown),-6,.69)+holly(0,76,.54)
}
function birdShape(kind,feathers=milk,wing=ice,accent=false){
 const hen=kind==="hen",dove=kind==="dove",goose=kind==="goose";
 if(goose)return p("M-20 0L-7 3C1 -2 5 8 6 0L6 -10Q7 -18 12 -18Q18 -19 18 -14Q18 -9 13 -10Q11 -7 13 1Q15 14 -1 14Q-17 15 -20 0Z",feathers,"#587998",.55)+p("M-15 4Q4 0 7 8Q-4 17 -15 4Z",wing)+p("M16 -15L24 -11L16 -10Z","#f19435")+o(13,-14,1.35,night);
 const legs=l("M-6 9L-6 15H-3M4 9V15H7","#ba6925",2);
 const outline=dove?"#265574":"#433543";
 const tail=hen?p("M-9 3Q-25 -3 -21 -11Q-17 -16 -11 -5Q-16 -18 -8 -16Q-3 -16 -4 -2Z",wing,outline,.7):p("M-8 5L-22 11L-19 2Q-10 0 -4 0Z",wing);
 const comb=hen?(o(7,-16,3.3,red)+o(11,-17,3.8,red)+o(15,-15,3,red)+el(16,-4,2.8,4,red)):"";
 const body=p("M-13 3Q-14 -4 -3 -5Q2 -6 2 -10Q4 -18 12 -14Q18 -12 16 -5Q14 -2 14 3Q12 13 1 13Q-11 13 -13 3Z",feathers,outline,dove?1.7:.65);
 const bib=accent?p("M4 -9Q15 -15 15 -7Q11 -3 13 1Q13 8 5 10Q-3 3 4 -9",accent):"";
 const w=dove?p("M1 2Q-9 9 -15 1L-27 -15Q-21 -17 -13 -10Q-22 -19 -15 -20L-9 -14Q-16 -26 -9 -23Q1 -16 1 2Z",milk,"#376887",1.9)+l("M-5 -1L-15 -10M-3 -3L-10 -14M-9 0L-19 -8","#7197ae",1.6):p("M2 4Q-3 -7 -16 2Q-9 13 2 4",wing)+l("M-10 2L-4 4M-12 4L-8 6","#f6ecce",.9);
 return legs+tail+comb+body+bib+w+p("M15 -9L22 -6L15 -4Z","#eda135")+o(11,-9,2.45,milk)+o(11,-9,1.6,night)+o(11.5,-9.6,.55,milk)
}
function heart(x,y,s){
 return group(x,y,p("M0 -4Q-10 -17 -16 -6Q-22 3 0 18Q22 3 16 -6Q10 -17 0 -4Z",glass)+l("M-13 -5Q-10 -10 -5 -7","#ffb490",2),0,s)
}
function pair(x,y,s=1){
 const dove=birdShape("dove");
 return group(x,y,group(-22,0,dove,0)+group(22,0,dove,0,-1,1),0,s)
}
function doves(id){
 if(id==="doveBall")return cap(0,10)+o(0,44,35,ref("b"),brass,2)+pair(0,43,.65)+holly(0,61,.43)+l("M-24 26Q-19 18 -8 16",milk,2);
 if(id==="lovebirds")return heart(0,48,1.82)+pair(0,35,.92)+bow(0,11,.48);
 if(id==="doveBranch")return use("sprig",-37,60,0,1.4)+use("sprig",37,60,0,-1.4,1.4)+pair(0,45,.97)+bow(0,54,.6)+heart(0,20,.49);
 if(id==="letter")return box(-30,35,60,40,light,2,honey,1.5)+p("M-30 36L0 58L30 36Z",milk,"#c49555",1.4)+l("M-30 75L-7 55M30 75L7 55",honey,1.4)+o(0,54,8,glass)+star(0,54,4,light)+pair(0,23,.78);
 return gift(0,44,1.2,red)+gift(29,63,.58,pine)+pair(0,28,.92)+bow(0,43,.62)
}
function basket(x,y,s=1){
 const wicker=el(0,1,36,10,"#753f19",gold,2.7)+p("M-36 0Q-33 24 -22 25Q-3 29 22 25Q33 23 36 0Q1 15 -36 0Z","#b76c32")+times(6,i=>{
   const x=i*10-25;
   return l(`M${x} 7L${n(x*.77)} 24`,"#f1b961",2)
  })+l("M-34 10Q0 22 34 10M-31 17Q0 28 31 17","#76432a",2.1)+l("M-36 1Q0 14 36 1","#f6c567",4.8)+times(12,i=>l(`M${i*5.6-32} ${n(2+Math.sin(i*.28)*5)}l2 4`,"#9e5824",1.1));
 return group(x,y,wicker,0,s)
}
function house(x,y,s,colour=red){
 return group(x,y,p("M-33 12V-29L0 -49L33 -29V12Z",colour,"#8c3129",1.3)+times(9,i=>l(`M${i*7-28} 10V-28`,"#a04533",.85))+p("M-39 -23L0 -55L39 -23L36 -18L0 -46L-36 -18Z",brown)+l("M-40 -25L0 -56L40 -25",milk,5.6)+box(-26,-18,52,30,"#472638",1.5,light,2.6)+box(-37,10,74,5,milk,1.4)+o(0,-30,6.7,night,light,2)+star(0,-30,4.8,gold),0,s)
}
function notes(x,y,s=1,a=0){
 const c="var(--note-ink,#965329)";
 return group(x,y,l("M-6 0V-17L8 -20V-4",c,2.7)+l("M-6 -14L8 -17",c,2.3)+el(-10,0,5,3.4,c)+el(4,-4,5,3.4,c),a,s)
}
function hens(id){
 const trio=(x,y,s,ginger=false)=>group(x,y,times(3,i=>{
  const palette=ginger?["#e7a338","#cc793d","#efa83e"]:[blue,milk,red];
  return group((i-1)*28,i===1?-6:4,birdShape("hen",palette[i],ginger?brown:[night,"#bc956b",ruby][i]),i===0?7:i===2?-7:0,i===2?-.85:.85,.85)
 }),0,s);
 if(id==="tricolor"){
  const perched=(x,coat,wing,s=1)=>{
   const feathers=p("M-10 -7Q-8 -17 0 -16Q10 -16 10 -5C10 0 18 5 13 13Q10 20 0 20Q-12 20 -14 12Q-16 6 -10 -7Z",coat,"#3f4556",1);
   const comb=o(-5,-16,3,red)+o(0,-18,4,red)+o(5,-16,3,red);
   const bib=p("M-13 1Q-3 4 -9 14Q-15 12 -13 1M13 1Q3 4 9 14Q15 12 13 1",wing)+l("M-3 9L0 12L3 9",coat===milk?gold:milk,1.7);
   const face=o(-5,-6,2.6,milk)+o(5,-6,2.6,milk)+o(-5,-6,1.75,night)+o(5,-6,1.75,night)+p("M-4 -3H4L0 4Z","#eca02b","#ad5526",.7);
   return group(x,57,group(0,-21,comb+feathers+bib+face),0,s)
  };
  return l("M-43 57H43",brass,4.2)+perched(-30,blue,night,.94)+perched(0,milk,"#cfb482",1.15)+perched(30,red,ruby,.94)+bow(0,62,.62)
 }
 if(id==="basket")return l("M-31 54Q-28 2 0 6Q28 2 31 54",brass,4)+basket(0,54)+trio(0,37,.86)+bow(0,61,.59);
 if(id==="barn")return house(0,65,1.05)+trio(0,55,.65)+holly(0,72,.36);
 if(id==="henNest")return el(0,60,36,14,"#a7592a")+trio(0,40,.94,true)+times(7,i=>group(0,58+i*1.6,l("M-37 -6Q0 13 37 -6",i%2?gold:"#d38732",1.7),i%2?8:-6,1-i*.034))+holly(0,66,.39);
 return cap(0,10,.85)+el(0,43,40,32,brass)+el(0,43,36,29,"#7e1931","#743a22",1.3)+trio(0,43,.71)+star(0,23,5.5,gold)+l("M-26 58Q0 69 26 58",gold,1.1)+bow(0,11,.56)
}
function callers(id){
 const choir=(x,y,s,blues=false)=>group(x,y,times(4,i=>group((i-1.5)*23,i%2?-1:1,birdShape("song",blues?"#338ec7":"#9f6151",blues?night:"#663c37",blues?milk:"#ee5928"),i%2?-4:3,i<2?.58:-.58,.58)),0,s);
 if(id==="robins")return use("sprig",-36,57,6,1.06)+use("sprig",36,57,-6,-1.06,1.06)+l("M-46 54Q0 50 46 54",brown,5)+l("M-43 52Q0 48 43 52",milk,3)+choir(0,43,.96)+notes(1,28,.8,-4)+bow(0,60,.67);
 if(id==="cuckoo")return house(0,62,1,"#bc6d32")+choir(0,56,.75,true)+o(0,30,7,milk,brass,2)+l("M0 25V30L5 31",night,1.1)+l("M0 75V82",gold,2.2)+o(0,82,4,brass);
 if(id==="harmony")return choir(0,39,.88)+p("M0 51Q-15 44 -31 48V70Q-12 66 0 74Q12 66 31 70V48Q15 44 0 51",milk,gold,2.4)+l("M0 52V72",honey,1.2)+times(5,i=>l(`M-26 ${52+i*3.2}q10 -1 21 2M5 ${54+i*3.2}q10 -3 21 -2`,"#726154",.7))+notes(-13,63,.42)+notes(19,63,.46)+notes(0,23,.72);
 if(id==="phone")return p("M-34 73L-25 48H25L34 73Z",red,ruby,1.5)+box(-35,70,70,6,ruby,2)+o(0,59,13,light,red,2)+o(0,59,6,glass)+times(9,i=>group(0,59,o(0,-9.2,1.8,red),40*i))+p("M-34 45Q-36 33 -24 33H24Q36 33 34 45Q30 49 20 45V40H-20V45Q-30 49 -34 45",red,ruby,1.3)+choir(0,25,.8,true)+l("M39 32L45 25M41 39L48 37M-39 32L-45 25M-41 39L-48 37",gold,2);
 const twin=group(-16,0,birdShape("song",blue,night,light),0,.8)+group(16,0,birdShape("song",blue,night,milk),0,-.8,.8);
 return l("M-35 37H35M-35 70H35M-31 37V70M31 37V70",brass,2.7)+group(0,25,twin)+group(0,58,twin)+notes(0,16,.45)
}
function hoop(x,y,r,angle=0){
 const arc=`M${n(-.75*r)} ${n(-.59*r)}A${r} ${r} 0 0 1 ${n(.42*r)} ${n(-.91*r)}`;
 return group(x,y,o(0,0,r,"none","#8d4b20",r*.44)+o(0,0,r,"none",brass,r*.34)+l(arc,light,1.8)+star(.66*r,-.73*r,.37*r,milk,4),angle)
}
function rings(id){
 const loop=(x,y,r)=>hoop(x,y,r,-12);
 if(id==="together")return times(5,i=>group(0,0,l(`M0 8L${(i-2)*17} ${n(26+12*Math.sin(i*.785))}`,gold,1.23)+hoop((i-2)*17,36+12*Math.sin(i*.785),11)))+bow(0,12,.61);
 if(id==="ringBox")return box(-33,14,66,47,ruby,8,gold,2.1)+box(-28,19,56,29,"#64162e",4,"#eb604c",1.4)+star(0,29,9,light,4)+p("M-33 47H33L41 61V75H-41V61Z",velvet,"#872331",1.5)+p("M-32 47H32L41 61H-41Z","#532037",gold,1.8)+times(5,i=>loop((i-2)*14,51,6.5))+box(-7,59,14,9,brass,2.2);
 if(id==="ringBow")return times(5,i=>{const x=[-34,-16,4,25,37][i],y=[46,59,62,54,35][i];return l(`M0 13L${x} ${y-10}`,i%2?red:gold,i%2?2.8:1.7)+hoop(x,y,10.5,i*12)})+bow(0,14,.91,-9);
 if(id==="ringTree")return p("M0 6L-35 74H35Z",fir,pine,2)+loop(-11,37,10)+loop(11,37,10)+loop(-23,59,10.8)+loop(0,59,10.8)+loop(23,59,10.8)+star(0,14,12,brass)+box(-8,74,16,7,brown);
 return times(5,i=>group(0,43,hoop(0,-21,14),i*72))+o(0,43,11,glass,brass,2.4)+star(-3,39,4,light,4)
}
function nest(x,y,s){
 return group(x,y,el(0,2,36,12,"#8e4821")+times(7,i=>group(0,i*1.4,l("M-36 -3Q1 9 36 -2",["#e5ac55","#9e582b","#f0c473"][i%3],2.3),i%2?6:-6,1-i*.025)),0,s)
}
function egg(x,y,r,c,a=0){
 return group(x,y,p("M0 -11C-6 -11 -13 9 0 9C13 9 6 -11 0 -11",c,"#8c6951",.55)+o(-1,-6,.9,"#9a826b")+o(4,1,1,"#ad8456")+o(-3,4,.9,"#927752"),a,r)
}
function pond(x,y,s=1){
 return group(x,y,el(0,0,44,21,"#2c78a3",ice,2.1)+times(5,i=>l(`M-34 ${i*6-12}q7 3 14 0t14 0t14 0t14 0t14 0`,ice,.76)),0,s)
}
function geese(id){
 const goose=birdShape("goose",milk,"#a7c4d9");
 if(id==="eggs")return group(0,32,goose,-5,1.49)+nest(0,59,1.09)+times(6,i=>egg((i-2.5)*11.6,i%2?51:55,.84,i%2?light:milk,(i-2)*4))+l("M-32 56Q0 69 32 56",gold,4)+holly(0,69,.36);
 if(id==="flight"){
  const fly=p("M-16 1L-9 -2L-15 -15Q-5 -15 0 -3L14 -5Q19 -6 20 -2Q16 1 10 -1L0 3L-7 11L-14 13L-9 4Z",milk,"#285478",1.3)+o(17,-3,1,night);
  return moon(-2,42,1.06)+times(6,i=>group([25,8,7,-13,-15,-34][i],[37,24,50,14,61,72][i],fly,-7,.67))
 }
 if(id==="pond")return pond(0,51,1.02)+times(6,i=>group((i%3-1)*23,i<3?30:54,goose,0,i<3?.53:-.56,.55))+flake(0,12,7);
 if(id==="eggBasket")return l("M-32 55Q-31 7 0 11Q31 7 32 55",brass,4.5)+basket(0,52)+times(6,i=>egg((i%3-1)*16,i<3?29:47,1.05,[milk,gold,ice,"#ec8564",light,"#4ecbab"][i],(i%3-1)*13))+bow(0,59,.84);
 return nest(0,59,1.15)+times(6,i=>group((i%3-1)*23,i<3?25:47,birdShape("goose",gold,"#eca14d"),-6,i%2?.56:-.56,.59))+holly(0,63,.46)
}
function ink(x,y,value,w,size,fill,outline="",weight=800){
 return `<text x="${x}" y="${y}" font-family="Georgia, 'Times New Roman', serif" font-size="${size}" font-weight="${weight}" fill="${fill}" ${outline?`stroke="${outline}" stroke-width="2.2" paint-order="stroke fill"`:""} text-anchor="middle" textLength="${w}" lengthAdjust="spacingAndGlyphs">${value}</text>`
}
function calendar(first){
 const date=first?"1":"31",yearValue=first?"2027":"2026",month=first?"JAN":"DEC";
 return group(0,0,box(-29,13,58,63,"#e1b267",4)+box(-31,9,62,64,milk,4,brass,1.5)+box(-31,9,62,19,red,3)+times(2,i=>box(i?14:-19,5,5,11,brass,2))+ink(0,24,month,27,14,milk)+ink(0,57,date,first?18:37,35,night)+ink(0,69,yearValue,30,11,ruby)+holly(23,66,.43,-30),first?-5:6)
}
function burst(x,y,r,color,angle=0){
 return group(x,y,times(14,i=>{
  const c=i%3?color:light,d=i%2?25:32;
  return group(0,0,l(`M0 -6L0 -${d-5}`,c,1.75)+o(0,-d,1.85,c)+o(0,-d-5,.8,light),i*(360/14))
 })+star(0,0,9,milk,7),angle,r/37)
}
function countdown(id){
 if(id==="clock"){
  const face=o(0,44,33,brass,"#663622",1.1)+o(0,44,29,"#fff3cc","#8d5c36",1.6)+o(0,44,26,"none",honey,.8);
  const ticks=times(60,i=>group(0,44,l(`M0 -25V-${i%5?23.7:21}`,night,i%5?.68:1.65),6*i));
  return cap(0,9)+face+ticks+ink(0,30,"12",11,8.5,night)+ink(0,65,"6",5,8.5,night)+ink(-18,47,"9",5,8.5,night)+ink(18,47,"3",5,8.5,night)+l("M-3 22L0 44L0 31",night,2.5)+l("M0 44L8 31",red,1.25)+o(0,44,3.4,red,honey,.8)+bow(0,11,.5)+star(-33,39,6,light,4)+star(33,28,4,milk,4)
 }
 if(id==="ball"){
  const city=times(9,i=>{
   let h=[15,22,12,18,28,16,21,13,19][i];
   return box(i*9-40.5,77-h,9,h,night)+times(Math.floor(h/5),j=>box(i*9-37,79-h+j*5,2.5,2.4,j%2?gold:milk))
  });
  return box(-2,1,4,70,brass)+o(0,29,23,ref("b"),ice,2)+times(7,i=>times(7,j=>{
   const x=(j-3)*6,y=(i-3)*6;
   return Math.hypot(x,y)<21?box(x-2.3,29+y-2.4,5.2,5.2,[milk,"#65bae2","#ffe094","#356ea1","#8aadd6"][((i*7+j)*3+i)%5],.65):""
  }))+star(15,16,10,milk,4)+star(-19,35,8,milk,4)+city
 }
 if(id==="finalPage")return calendar(false);
 if(id==="horns"){
  const horn=p("M-3 5L-14 -42H14L3 5Z",red,gold,1.55)+p("M-13 -38L10 -27L9 -21L-11 -31ZM-7 -17L6 -11L5 -6L-6 -12",light)+box(-4,2,8,10,brass,1.8);
  return group(-4,56,horn,-42,1.02)+group(7,56,horn,42,1.05)+bow(0,59,.75)+burst(0,24,16,gold)
 }
 return pond(0,48,1.1)+times(7,i=>group(i<3?-24+24*i:-32+21*(i-3),i<3?33:54,birdShape("goose",milk,ice),0,i<3?.5:-.45,.55))+star(0,14,7,light)
}
function newYear(id){
 if(id==="newPage")return calendar(true);
 if(id==="balloons")return times(4,i=>{
   const x=(i-1.5)*23,y=i%2===0?27:42;
   return l(`M${x} ${y+12}Q${x} 67 0 76`,light,.96)+el(x,y,13.3,19.5,[glass,ref("b"),ref("e"),ref("h")][i],light,.66)+ink(x,y+7,"2027"[i],14,22,milk)+el(x-5,y-12,2,3,milk)
 })+bow(0,74,.41);
 if(id==="sunrise")return o(0,40,28,ref("h"),light,1.5)+times(9,i=>group(0,41,l("M0 -31V-36",gold,2.6),i*20-80))+p("M-46 61L-22 29L-6 50L10 37L19 43L31 25L47 61Z","#2b80a6")+p("M-32 42L-22 29L-13 41L-21 38ZM21 39L31 25L39 42L30 35Z",milk)+p("M-42 59Q-22 54 0 60T42 59V76H-42Z",night)+ink(0,74,"2027",72,27,light);
 if(id==="marquee")return box(-45,18,90,49,red,6,brass,2.2)+box(-39,24,78,37,"#9a1832",2,light,.8)+times(11,i=>o(-38+i*7.6,21,1.66,light)+o(-38+i*7.6,64,1.66,light))+ink(0,54,"2027",72,33,milk)+star(0,14,11,brass);
 return burst(-24,16,15,red,8)+burst(24,16,15,pine,13)+ink(0,58,"2027",95,38,"var(--year-ink,#942539)")+star(0,71,6.3,gold)
}

/* The Christmas Eve trip is in three parts. A sleigh crosses the calendar,
   a letter goes out from the Forum and a reindeer wins the race. */
function courier(x,y,scale,coat,outline,leap=0){
 const antlers=l("M17 -10L12 -18M14 -15L9 -15L7 -19M12 -18L14 -23M11 -18L8 -22",coat,2.15);
 const legs=l("M-9 1L-16 8L-24 10M-7 4L-9 11L-15 16M5 1L12 8L18 4M6 0L15 1L21 -1",coat,3.25);
 const body=p("M-14 2Q-19 0 -20 -5Q-16 -6 -13 -3Q-11 -6 2 -4Q7 -3 11 -10Q13 -15 18 -13L24 -9Q25 -6 19 -6L16 -7L12 1Q8 9 -4 6Q-14 7 -14 2Z",coat,outline,.6);
 const scarf=l("M9 -7L15 -3",red,3.8)+o(13,-1,2,gold)+o(18,-10,1.35,milk)+o(24,-8,2.7,red);
 return group(x,y,antlers+legs+body+scarf,leap,scale)
}
function sleighRide(){
 const line="#673e30",harness=l("M61 35Q75 47 101 27",honey,1.7);
 const sled=p("M19 29Q32 33 50 32Q60 32 64 26Q63 42 51 43H31Q22 43 19 29Z",red,ruby,1.35)
  +l("M19 29Q31 35 50 33Q62 33 64 26M30 44L27 49M52 43L56 48M20 49H57Q68 49 68 42",gold,2.85)
  +star(42,38,4.2,light);
 const driver=p("M35 32Q34 19 43 18Q51 16 53 26L59 30L55 34Z",red,ruby,.8)
  +p("M39 20Q39 8 49 11L53 17L56 19L54 21Q54 30 48 29L43 25L42 20Z",milk,line,.7)
  +p("M42 15Q51 13 53 19L46 21Z","#edb480")+o(49,17,1.2,night)
  +p("M32 12Q46 1 52 13L40 16Z",red)+l("M39 16L52 13",milk,3)+o(32,13,2.9,milk)
  +p("M20 30Q13 20 28 18Q39 24 36 32Z",pine)+l("M24 19L27 17L26 14M28 17L32 16",pine,3.5);
 const sky=o(77,28,24,"#ffdf89")+o(79,26,22,"#ffefc2")+star(8,19,4.6,gold,4)+star(102,46,4.5,gold,4)+star(61,13,3,red,4)+star(123,5,3,gold,4);
 return fig(137,56,sky+harness+driver+sled+courier(101,25,1.06,line,line,-7))
}
function mailFlight(id){
 if(id!=="sleigh")return flightLine(id);
 const trail='<path d="M3 24C31 22 46 -1 54 13C61 30 24 25 41 17Q52 11 83 22" stroke="#ffdf86" stroke-width="2" stroke-dasharray="5 5" fill="none"/>';
 const mail=box(-19,-12,38,24,milk,2,"#183c63",1)+l("M-18 11L-4 -1M18 11L4 -1","#95afc4",1.45)+p("M-18 -11L0 3L18 -11",light,honey,1.4)+o(0,1,5,red,ruby,1)+star(0,1,3,light);
 const runners=l("M-24 11H18Q26 11 26 6M-15 13V18M14 13V18M-25 18H17Q30 18 30 10","#ffdd89",2.35);
 const wings=p("M-18 5Q-26 5 -27 2L-22 1Q-32 1 -33 -4L-25 -5Q-38 -5 -39 -12L-19 -9Z",milk);
 return fig(145,40,trail+star(20,9,4.2,milk,4)+star(65,28,4.5,light,4)+group(106,17,wings+mail+runners,-9,.92)+star(139,6,3.1,light,4))
}
function relay(id){
 if(id!=="sleigh")return flightLine(id);
 const flag=box(0,0,2.4,35,"var(--post-ink,#225379)",1)+o(1,0,2.7,gold)+p("M2 2H24L19 8L24 15H2Z",red)+ink(11,12,"24",12,10,milk);
 const lane=l("M3 40H155","#73a2bc",2.4)+l("M16 36H35M40 38H68M117 36H135","#8cbbd3",1.8);
 return fig(158,44,lane+group(124,4,flag)+courier(39,25,.82,"var(--deer,#75422e)",brown,-9)+courier(89,23,1,"var(--deer,#75422e)",brown,1)+star(5,17,4.4,gold,4)+star(62,9,4.3,gold,4))
}
/* A tree assembled from the league's reading list. */
function caseTree(id){
 if(id!=="tree")return vignette(id,2);
 function volume(y,w,color,title,tilt){
  const x=w/2;
  const cover=box(-x,0,w,12,color,2)+l(`M${2-x} 1H${x-2}`,milk,.62);
  const bands=l(`M${4-x} 2V10M${6-x} 2V10M${x-4} 2V10M${x-6} 2V10`,light,.85);
  const label=title?ink(0,9.3,title,Math.min(w-18,43),8.6,milk):star(0,6,3.85,light);
  return group(0,y,cover+bands+label,tilt)
 }
 const books=volume(68,91,night,"APDA",0)+volume(57,78,fir,"",-.8)+volume(46,64,ruby,"",.7)+volume(35,54,pine,"",-2)+volume(24,39,fir,"",2)+volume(13,25,pine,"",0);
 const garland=l("M-20 34Q5 25 17 25M-31 49Q6 51 23 34","#f3c460",1.4)+times(7,j=>o([-17,-6,6,17,-23,-9,13][j],[33,29,26,25,49,49,41][j],2.25,j%2?milk:"#ffcd45",honey,.5));
 return fig(108,92,group(54,5,books+garland+star(0,6,11,gold)+star(0,6,5.4,light)+holly(2,58,.34,4)))
}
function bubbleTree(id){
 if(id!=="tree")return vignette(id,2);
 const snow=p("M1 30Q2 26 9 28Q13 24 16 27Q22 24 26 28Q30 26 34 30H1Z",milk,"#769ec0",.8);
 return fig(35,31,group(17,4,evergreen(0,0,.367))+snow)
}
function simpleHen(j){
 const coat=["var(--hen,#2a659d)",milk,"var(--hen-red,#d4373a)"][j],stroke=["#224466","#9c6428","#862639"][j];
 const wing=[night,"#dfa849",ruby][j];
 return p("M-9 1Q-15 -3 -12 -7L-4 -3Q0 -2 1 -6C2 -11 10 -11 10 -5L10 1Q10 9 1 9Q-8 9 -9 1Z",coat,stroke,1.12)
  +p("M-7 0Q-1 -2 3 3Q-3 7 -7 0Z",wing)+o(2,-10,2.3,red)+o(5,-11,2.5,red)+o(8,-10,2.1,red)
  +p("M10 -6L15 -4L10 -2Z","#df9326")+o(6,-5,2,milk)+o(6,-5,1.21,night)+l("M-2 9V11M3 9V11",gold,1.9)
}
function chatHens(id){
 if(id!=="tricolor")return medalHens(id);
 return fig(85,29,times(3,j=>group(13+29*j,17,simpleHen(j),0,j===2?-.97:.97,.97)))
}
function mailChoir(id){
 if(id!=="robins")return singers(id);
 const bird=p("M-10 6L-16 3L-10 0Q-8 -3 -1 -3Q-2 -9 4 -10Q12 -10 10 -2L9 2Q8 10 0 10Q-8 10 -10 6Z",milk,"#cce5f4",1)
  +p("M0 -2L10 -4Q10 6 3 8Q-2 5 0 -2Z","#ed5434")+p("M-11 1L1 0L-4 6Z","#81abc9")+l("M-11 1L-4 4L0 0",night,.9)+o(6,-6,1.39,night)+p("M10 -7L15 -6L10 -3Z",light);
 return fig(150,35,l("M4 30H146","#a6c9e4",1.25)+times(4,j=>group(17+38*j,18,bird,j%2?-4:3,j>1?-1:1,1))+notes(73,11,.43,-9)+notes(36,12,.45)+notes(115,11,.38))
}
function pepSection(id){
 if(id!=="robins")return singers(id);
 const birds=times(4,j=>{
  const x=18+j*37,s=j<2?1:-1;
  const head=group(x,16,o(0,-3,8,brown)+o(2,-1,6,"#d8472c")+o(3,-5,1.9,milk)+o(3,-5,1.15,night)+p("M7 -4L14 -2L7 0Z",gold),0,s,1);
  const jersey=p("M-13 0L-7 -4L0 -2L7 -4L13 0L17 8L11 11L8 8V18H-8V8L-11 11L-17 8Z",j%2?red:blue,night,.94)+l("M-8 15H8M-14 6L-11 5M14 6L11 5",milk,1.15)+ink(0,12.5,"APDA"[j],10,12.5,milk);
  return head+group(x,23,jersey)
 });
 return fig(149,43,birds+notes(36,12,.48,7)+notes(111,12,.48,-5))
}
function crew(id){
 if(id!=="pond")return gooseRow(id);
 const oar=l("M0 0L-16 19",honey,1.8)+p("M-14 14L-21 20L-17 24L-11 16Z",red);
 const boat=p("M4 26H259L238 35H27Z","var(--varsity,#164571)","#bb803b",1.35)+l("M23 30H239",gold,1.5);
 const geese=times(6,j=>group(37+j*37,16,gooseOnIce(),0,.7));
 const ice=l("M12 38Q17 35 23 38"+times(19,()=>"t12 0"),"#7dadc9",1.5);
 return fig(263,49,ice+geese+boat+times(6,j=>group(46+j*37,22,oar)))
}
function foldedGeese(id){
 if(id!=="pond")return gooseRow(id);
 const crane=p("M-17 -3L-2 1L6 -15L14 -13L18 -10L10 -11L7 4L-2 11L-12 8Z",milk,"#507595",1.25)
  +p("M-17 -3L-1 2L5 -9L6 5L-2 11Z","#9dc6dc","#507595",.9)+p("M-17 -3L6 5L-5 -7Z",milk,"#507595",.85)
  +p("M14 -13L18 -10L12 -11Z",gold)+o(10,-13,1,night)+l("M4 -8L9 -7",red,2.3);
 return fig(234,34,times(6,j=>group(19+j*39,18,crane,j%2?-3:2,j<3?1:-1,1))+l("M2 31H232","#94b9ce",1.6))
}
function clockFace(watch=false){
 const extra=watch?box(15,.2,8,4,gold,1.4)+box(27,3,5,5,red,1.1):"";
 const face=o(19,20,16.5,"#e9ad3a","#995317",1.2)+o(19,20,13.95,milk);
 const ticks=times(12,j=>group(19,20,l("M0 -11V-12",night,j%3?1.05:1.8),30*j));
 const hands=l("M17 10L19 20L19 13",night,2.25)+l("M19 20L25 12",red,1.5)+o(19,20,2,red);
 return extra+face+ticks+hands
}
function dial(id,watch=false){
 return id==="clock"?fig(38,38,clockFace(watch)):vignette(id,8)
}
function forumWatch(id){
 if(id!=="clock")return vignette(id,8);
 const paper=box(0,0,29,31,milk,2,honey,1.3)+box(0,0,29,8,red,1.5)+l("M7 0V4M22 0V4",night,2.8)+ink(14.5,25,"31",18,18,night);
 const clock=clockFace();
 return fig(69,40,group(1,6,paper,-6)+group(30,0,clock)+bow(50,4,.25))
}

function sketch(id,i){
 if(i===0)return firstNight(id);
 if(i===1)return eve(id);
 if(i===2)return morning(id);
 if(i===3)return doves(id);
 if(i===4)return hens(id);
 if(i===5)return callers(id);
 if(i===6)return rings(id);
 if(i===7)return geese(id);
 if(i===8)return countdown(id);
 return newYear(id)
}
const fig=(w,h,inside,cls="")=>`<svg xmlns="http://www.w3.org/2000/svg" aria-hidden="true" focusable="false" class="${cls}" viewBox="0 0 ${w} ${h}" width="${w}" height="${h}" stroke-linejoin="round" stroke-linecap="round" style="display:block;pointer-events:none;overflow:visible">${inside}</svg>`;
function socket(i,color,size=1){
 const bulb=p("M-3.6 2.2C-6.3 7 -2.6 13 0 15Q7 8 3.6 2.2Z",color,"#805123",.45)+l("M-1.9 5Q-2.2 8 .2 11","#fff3ce",1.2)+box(-2.8,-.9,5.6,4.3,"var(--wire,#174c3c)",.8);
 return group(0,0,bulb,[-10,11,6,-12,4,9][i%6],size)
}
function homeLayout(w){
 const mobile=w<=810,inner=mobile?.93*w:w<=1170?.94*w:Math.min(1116,.92*w);
 const share=w<=980?1.3:w<=1170?1.55:1.62;
 const gap=w<=980?28:w<=1170?34:Math.min(.038*w,47);
 const col=mobile?inner:(inner-gap)*share/(share+1);
 const size=mobile?Math.min(86,.164*w,Math.max(38,w-262)):Math.min(95,.093*w);
 const inset=mobile?Math.max(0,col/2-194):Math.max(0,col/2-209);
 const pin=(w-inner)/2+col-inset-size/2+(w<=430?5:0);
 return {pin,size}
}
function stampOutline(){
 // Perforations run along all four edges of the paper.
 return "M0 0"+times(12,()=>"h2q1.1 3 2.3 0h1.7")+times(13,()=>"v2q-3 1.1 0 2.3v1.7")+times(12,()=>"h-1.7q-1.2 -3 -2.3 0h-2")+times(13,()=>"v-1.7q3 -1.2 0 -2.3v-2")+"Z"
}
function forumStamp(id){
 const field=pine;
 const paper=p(stampOutline(),"#fffbee","#b18349",.76)+box(5,5,62,68,"none",0,field,1.45)+box(8,8,56,62,"none",0,field,.54)+box(8,57,56,13,field)+ink(36,67,"A P D A",36,10,milk);
 const face=box(8.4,8.4,55.2,48.5,"#d5eaf0")+group(36,8,doves(id),0,.575);
 const mark="var(--post-ink,#34516a)";
 const waves=times(3,j=>l(`M1 ${30+j*8}q8 -5 17 0t17 0`,mark,1.65));
 const cancel=group(58,40,o(0,0,32,"none",mark,1.6)+o(0,0,28,"none",mark,1)+l("M-25 -9H25M-25 10H25",mark,1.2)+ink(0,5,"DEC 26",46,14,mark)+ink(0,21,"2026",27,11,mark)+star(0,-18,6,mark,6)+o(-14,-16,1.9,mark)+o(14,-16,1.9,mark),-10);
 return fig(166,94,group(91,4,paper+face,5)+alpha(.83,waves+cancel),"apda-post")
}
function laurel(x,y,s,side){
 const leaf=p("M0 0Q-4 -8 6 -12Q9 -4 0 0","var(--ivy,#257455)");
 const branch=l("M-2 0C-21 -3 -37 -24 -34 -44","var(--ivy,#125244)",1.9)+times(6,i=>{
  const t=i/6;
  return group(-34*Math.sin(t*Math.PI/2)-4,-2-39*t,group(0,0,leaf,-11+i*3,.8)+group(-1,0,leaf,-105+i*10,.89),-28+i*7)
 })+o(-32,-23,3.8,red)+o(-37,-18,3.6,red)+o(-28,-18,3.5,red);
 return group(x,y,branch,0,s*side,s)
}
/* Dec 23. A wire on Home, a bough above the Forum menu and a college
   pennant line on Standings. These stay exactly as they are on night one. */
const palettes={
 bells:[red,"#e7a722","#248352",red,"#e7a722","#387da1"],
 canes:[red,"#fff5c9",red,"#fffcea"],
 mittens:["#266794","#8fc2d8","#eac153","#3080a6"],
 globes:["#e9bd5a","#ffde95","#efa629"],
 candles:[red,pine,gold]
};
function firstTrim(site,id,w){
 const small=w<600,colors=palettes[id],ink="var(--wire,#16513e)";
 if(site==="forum"){
  const border=box(0,27,w,4,"#fffbeb")+times(Math.floor((w+2)/14),j=>group(j*14,27,p("M0 4L3 0H12L9 4Z",j%2?pine:red)));
  const size=small?.34:.399,mid=w/2;
  const pair=(dx,s=1)=>group(mid+dx,21,use("sprig",0,0,-8,.92)+use("sprig",8,1,8,.89)+use("sprig",24,1,-4,1.12)+holly(30,0,.27),0,s,1);
  const greens=pair(-11,-1)+pair(11)+holly(20,23,.38,1)+holly(w-20,23,.38,-2);
  const stem=times(2,j=>group(mid+(j?1:-1)*59,23,l(`M0 0q${n((w/2-88)*.54)} 3 ${n(w/2-88)} -1`,ink,1.6)+times(Math.max(1,Math.round((w/2-87)/37)),k=>o(11+k*37,1.3,2.4,colors[k%colors.length])),0,j?1:-1,1));
  return fig(w,31,border+stem+greens+group(mid,1,firstNight(id),0,size),"apda-bough")
 }
 const loops=site==="home"?Math.max(2,Math.round(w/(small?162:222))):3;
 const pitch=w/loops,apex=small?6:8,droop=site==="home"?(small?15:25):(small?17:23);
 const wire=t=>apex+droop*t*(1-t);
 const loop=times(loops,i=>group(i*pitch,0,l(`M0 ${apex}q${n(pitch/2)} ${droop/2} ${n(pitch)} 0`,site==="home"?ink:"#9a6630",site==="home"?1.8:1.46)));
 const hooks=times(loops-1,i=>holly((i+1)*pitch,apex+1,small?.23:.315));
 const pin=site==="home"?pitch*(Math.floor(loops/2)-.5):w/2;
 const pSize=id==="candles"?(small?.34:.415):(small?.382:.47);
 let decorations="";
 for(let run=0;run<loops;run++){
  const count=Math.max(3,Math.round(pitch/(site==="home"?(small?23:32):(small?20:34))));
  decorations+=times(count,j=>{
   const t=(j+.5)/count,x=pitch*(run+t);
   if(Math.abs(pin-x)<(small?23:29))return "";
   const c=colors[(run*count+j)%colors.length];
   const flag=site==="home"?socket(run*count+j,c,small?.86:1.11):
   p("M-8 0H8V14L0 19L-8 14Z",c,"#783c26",.35)+l("M-7 2H7",light,1.5)+star(0,9,4,milk);
   return group(x,wire(t),flag,(droop/pitch)*(1-2*t)*48,site==="standings"?(small?.72:.96):1)
  })
 }
 const tie=group(pin,wire(.5)-6,use("sprig",-6,4,201,.85)+use("sprig",6,4,-21,.85)+group(0,-1,firstNight(id),0,pSize));
 return fig(w,site==="home"?44:43,loop+decorations+hooks+tie)
}
/* The sleigh follows its own route along a heading, never across the links. */
function flightLine(id,reverse=false){
 const track=l("M3 34Q22 29 44 36T94 28",gold,1.6)+l("M24 44Q39 39 56 44T93 34","#d09233",.96);
 const stars=star(14,25,3.9,gold,4)+star(40,31,5.5,gold,4)+star(71,22,3.5,gold,4)+o(60,37,1.6,gold)+o(26,28,1.6,gold);
 const illustration=group(119,2,eve(id),0,.64);
 return fig(156,59,group(reverse?156:0,0,track+stars+illustration,0,reverse?-1:1,1))
}
function vignette(id,i){
 return fig(106,92,group(53,3,sketch(id,i)))
}
function cup(id,small=false){
 const bowl=p("M30 45H84Q80 66 63 68L65 75H49L51 68Q34 66 30 45Z","#eab333","#945425",1.35);
 const handles=l("M33 48Q9 34 22 51Q28 59 41 60M81 48Q105 34 92 51Q86 59 73 60",gold,4.4);
 const lid=box(26,43,62,6,"#f2bc41",2,honey,1)+l("M30 45H84",light,1.6);
 const base=small?box(36,74,42,9,night,1,gold,2)+l("M41 78H73",gold,2):box(36,74,42,11,night,1,gold,1.4)+ink(57,82.6,"APDA",29,9,milk);
 const top=id==="tree"?evergreen(57,6,.61)+bow(57,39,.37):group(57,1,morning(id),0,.59);
 return fig(114,88,laurel(33,71,.68,1)+laurel(81,71,.68,-1)+handles+bowl+star(57,57,6,milk)+top+lid+base)
}
function ribbonParcel(id){
 return fig(125,67,l("M2 60H122",red,3)+l("M9 63H118",gold,1.45)+group(63,1,doves(id),0,.768)+group(28,58,use("sprig",0,0,-160,.69))+use("sprig",94,58,-20,.69))
}
function medalHens(id){
 if(id!=="tricolor")return vignette(id,4);
 return fig(100,58,group(50,-5,hens(id),0,.92))
}
function singers(id){
 if(id!=="robins")return vignette(id,5);
 const bird=birdShape("song","#955748","#583736","#df4428");
 const flock=times(4,j=>group([19,46,77,102][j],j===0?25:26,bird,j%2?3:-5,j<2?.617:-.617,.617));
 return fig(123,44,l("M3 35Q57 32 119 35",brown,3.3)+l("M10 33Q64 31 116 33","#adcee1",1.7)+flock+notes(58,13,.51,-6)+notes(11,11,.39,5)+use("sprig",8,35,6,.7)+use("sprig",116,35,-187,.62))
}
function chain(id){
 if(id!=="together")return vignette(id,6);
 const links=times(5,i=>group((i-2)*18,-4+6*Math.sin(i*Math.PI/4),hoop(0,0,10.7,i*17)));
 return fig(138,35,group(69,17,l("M-61 -14Q0 9 61 -14","#8e602a",1.45)+links+holly(-56,-10,.27,18)+holly(56,-10,.27,-18)))
}
function gooseRow(id,wide=false){
 const spread=wide?70:37,w=spread*6;
 const onIce=id==="pond"||id==="goslings";
 const formation=times(6,j=>{
  const x=(j+.5)*spread,turn=j<3?1:-1,up=j%2===1;
  if(id==="flight"){
   const fly=p("M-16 1L-9 -2L-15 -15Q-5 -15 0 -3L14 -5Q19 -6 20 -2Q16 1 10 -1L0 3L-7 11L-14 13L-9 4Z",milk,"#285478",1.55)+o(17,-3,1,night);
   return group(x,16+Math.abs(2.5-j)*4,fly,-8,.83)
  }
  if(onIce){
   return group(x,up?19:21,gooseOnIce(id==="goslings"),0,turn*.72,.72)+l(`M${x-15} 30q6 2 13 0t16 0`,"#497f99",1.4)
  }
  const tone=id==="eggs"?(j%2?light:milk):[red,gold,blue,pine,red,blue][j];
  return nest(x,27,.44)+egg(x,18,1.11,tone,(j-2.5)*4)
 });
 const water=onIce?l(`M2 32H${w-2}`,"#a4cbe0",3)+l(`M11 36H${w-11}`,"#c7e1ec",1):"";
 return fig(w,40,water+formation)
}
function finale(id){
 if(id!=="year")return vignette(id,9);
 const fire=(x,y,r,c,a)=>group(x,y,times(12,i=>group(0,0,l(`M0 -7V-${i%2?10:15}`,i%3?c:"#c48417",2)+o(0,i%2?-14:-19,1.55,c),30*i))+star(0,0,5,gold,6),a,r/20);
 return fig(202,43,fire(32,20,19,red,9)+fire(170,20,19,pine,-8)+fire(11,29,8,gold,5)+fire(191,29,8,gold,18)+ink(101,32,"2027",87,35,"var(--year-ink,#982a3b)")+star(54,11,4,gold,4)+star(149,11,4,gold,4))
}
/* Every addition has a permanent host element. Each host owns its own
   space, so that dates may be viewed together at their original scale. */
function ringMark(id,j){
 const ribbon=id==="ringBow"?bow(15,3,.17):id==="ringTree"?star(15,2,3,gold):"";
 const area=id==="ringBox"?box(2.6,2.8,24.8,24.7,"none",3,ruby,1.45):"";
 const ring=o(15,15,11,"none","var(--hoop,#ad6a1b)",2.25)+l("M5.5 9.7Q8 4 15 4","#f6c84c",1.55);
 const glint=id==="halo"?o(24,8,2.62,red):star(23,7,3.5,gold,4,j*9);
 return area+ring+glint+ribbon
}
function rankMark(id,j){
 if(id==="tricolor")return group(14.8,15,simpleHen(j),0,.99);
 const coat=(id==="henNest"?["#eab342","#b06b2d","#db802d"]:["var(--hen,#3a6eaa)",milk,"var(--hen-red,#ce3a43)"])[j];
 const shade=[night,"#b28b54",ruby][j];
 const circle=id==="henMedal"?o(15,14,12,gold):"";
 const base=id==="basket"?basket(15,20,.31):id==="barn"?house(15,21,.32):"";
 const wing=group(15,14,birdShape("hen",coat,shade),0,.62);
 const bands=box(2,24,26,1.75,["var(--hen,#316398)","#c29753","var(--hen-red,#bb3747)"][j],.8);
 return circle+base+wing+bands
}
function seasonGift(id){
 const knot=bow(34,20,.43);
 if(id==="boxing")return fig(68,31,pair(34,14,.63)+knot);
 return fig(68,31,group(34,1,doves(id),0,.35)+l("M4 25H19M49 25H64",gold,1.4))
}
/* A fountain-pen signature to close the year's conversations. */
function signOff(id){
 if(id!=="year")return vignette(id,9);
 const c="var(--post-ink,#164c79)",a="var(--pen-fine,#306b90)";
 const two=l("M0 -5C-3 -17 20 -21 14 -9C11 -2 -8 5 -7 11Q-3 8 4 11T17 10",c,3.2)+l("M-4 11Q-1 10 7 12T18 10",a,1.15);
 const zero=l("M3 -9C-10 13 2 20 12 4C25 -23 6 -19 1 -6",c,2.8);
 const seven=l("M-4 -10Q-6 -17 2 -15T18 -15Q3 1 1 12M-3 1L11 -1",c,2.85);
 const line=l("M0 14Q11 15 22 10C39 1 8 4 21 13Q33 18 47 12M56 18C97 13 127 21 146 10Q152 6 149 4C141 1 135 12 146 13Q155 14 164 7",a,1.45);
 const nib=p("M0 0L3 -17L18 -18L18 -4Z","#e5b03d","#915822",1.3)+l("M0 0L10 -11","#73511d",1)+o(10,-11,1.8,c)+p("M5 -19L21 -3L26 -9L10 -25Z",c)+p("M10 -24L26 -10L44 -37Q40 -44 32 -44Z",red,ruby,1.2)+l("M9 -23L24 -8M28 -39L40 -29",gold,1.7);
 return fig(202,53,group(2,30,line+group(50,0,two)+group(75,0,zero)+group(99,0,two)+group(122,0,seven)+group(164,7,nib,4,.69),-3))
}
/* The year is drawn with chamfered corners like the numbers on an
   intercollegiate letter jacket. */
function varsityYear(id){
 if(id!=="year")return vignette(id,9);
 const ink="var(--varsity,#133f68)";
 const two="M0 8V4L4 0H16L20 4V13L5 20V23H15V20H20V28H0V17L15 10V5H5V8Z";
 const zero="M0 4L4 0H16L20 4V24L16 28H4L0 24ZM5 5V23H15V5Z";
 const seven="M0 0H20V6L11 28H5L15 5H5V9H0Z";
 const year=[two,zero,two,seven].map((path,i)=>group(46+25*i,8,p(path,ink,"var(--varsity-outline,#f5bd54)",2.3)+p(path,ink,milk,.45))).join("");
 const frond=times(6,j=>group(39-j*5,34-j*j*.68,p("M0 0Q-7 4 -10 0Q-4 -3 0 0",pine)+p("M0 0Q-7 -1 -4 -9Q1 -7 0 0",fir),9*j))+l("M40 34Q15 32 10 10",pine,1.5)+o(20,33,2.7,red)+o(12,30,2.1,red)+star(10,5,5.4,gold);
 return fig(187,43,frond+group(187,0,frond,0,-1,1)+year)
}
function forumChain(id){
 if(id!=="together")return chain(id);
 const link=times(5,i=>hoop(39+18*i,13+8*Math.sin(i*Math.PI/4),10.2,i*17));
 const hook=group(0,0,o(10,1,4,gold,honey,1)+o(10,1,1.7,milk)+l("M10 1Q10 12 30 13",honey,2.45)+l("M11 1Q10 10 30 12",gold,1.8));
 return fig(150,35,hook+link+group(150,0,hook,0,-1,1))
}
function gooseOnIce(lightFeet=false){
 const body=lightFeet?"#efbe57":milk,wing=lightFeet?"#c57426":"#6990ae";
 return p("M-20 1L-13 3Q-7 -2 3 1L4 -9Q4 -18 11 -18Q18 -18 17 -12L16 -8L11 -8Q13 -2 15 3C18 12 8 14 0 14Q-16 14 -20 1Z",body,"#3f6481",1.3)
  +p("M-13 4Q1 1 8 7Q-4 16 -13 4Z",wing)+l("M-10 5L-5 7M-6 5L-2 6",milk,1.3)
  +p("M17 -14L24 -11L23 -9L16 -9Z","#e59124",honey,.55)+o(12,-13,1.4,night)+l("M8 -5L12 -6",red,2.6)
}
function installPieces(root,site,ids,w,start=0){
 const d=root.ownerDocument||root,pieces=[];
 const find=q=>root.querySelector(q),all=q=>Array.from(root.querySelectorAll(q));
 function place(i,host,where,name,art,style=""){
  if(!host||!ids[i])return;
  const node=d.createElement("span");
  node.setAttribute("aria-hidden","true");
  node.dataset.seasonPiece=name;
  node.dataset.addition=String(i);
  node.dataset.design=ids[i];
  if(style)node.setAttribute("style",style);
  node.innerHTML=art;
  host[where](node);
  pieces.push(node);
  return node
 }
 ids.forEach((id,i)=>{
  if(i<start)return;
  const put=(host,where,name,art,css)=>place(i,typeof host==="string"?find(host):host,where,name,art,css);
  if(site==="home"){
   switch(i){
   case 0:put("#apda-home .cover","prepend","lights",firstTrim(site,id,w));break;
   case 1:put("#agenda header .filters","before","journey",id==="sleigh"?sleighRide():flightLine(id));break;
   case 2:{
    const {pin,size}=homeLayout(w);
    put("#apda-home .cover","append","campus",caseTree(id),`--x:${n(pin/w*100)}%;--size:${n(size*1.07)}px`);
    break
   }
   case 3:put("#apda-home .recent header h2","after","parcels",ribbonParcel(id));break;
   case 4:put("#apda-home .lesson>div:first-child h2","append","roost",medalHens(id));break;
   case 5:put("#index-name","append","choir",singers(id));break;
   case 6:{
    const bar=find("#apda-home .recap h4");
    if(bar)put(bar,"append","links",chain(id));
    else put("#apda-home .recent","append","links",chain(id));
    break
   }
   case 7:put("#apda-home .speeches ol","before","speech-line",gooseRow(id,true));break;
   case 8:put("#agenda .tail a:last-child","before","time",vignette(id,8));break;
   case 9:put("#apda-home .cover","after","first-light",finale(id));break
   }
  }else if(site==="forum"){
   const menu=find("#af-wrapper #forum-header"),category=find('#af-wrapper .title-element[id^="forum-category-"]');
   const overview=find("#af-wrapper .main-title-overview"),list=find("#af-wrapper .content-container");
   if(!overview||!menu)return;
   switch(i){
   case 0:put(menu,"before","evergreen",firstTrim(site,id,w<=768?w:Math.min(w*.92,1068)));break;
   case 1:put(category||overview,"append","delivery",mailFlight(id));break;
   case 2:{
    const icon=list?.querySelector(".forum-status");
    if(icon)put(icon,"prepend","story",bubbleTree(id));
    else put(menu,"after","story-alone",vignette(id,2));
    break
   }
   case 3:put(overview,"append","postmark",forumStamp(id));break;
   case 4:{
    const icon=all("#af-wrapper .forum-status")[2];
    if(icon)put(icon,"prepend","perch",chatHens(id));
    else put(list||overview,"after","perch-alone",medalHens(id));
    break
   }
   case 5:{
    const stats=find("#af-wrapper #statistics .title-element");
    if(stats)put(stats,"append","chorus",mailChoir(id));
    else put(find("#af-wrapper #read-unread")||list||overview,"before","chorus-alone",singers(id));
    break
   }
   case 6:put(find("#af-wrapper #forum-breadcrumbs")||menu,"prepend","chain",forumChain(id));break;
   case 7:put(find("#af-wrapper #bottom-navigation")||find("#af-wrapper"),"after","flock",foldedGeese(id));break;
   case 8:{
    const last=all("#af-wrapper .forum-name .forum-stats").at(-1);
    if(last)put(last,"append","post-time",forumWatch(id));
    else put(list||overview,"after","clock-alone",dial(id));
    break
   }
   case 9:{
    const legend=find("#af-wrapper #read-unread");
    if(legend&&w>940)put(legend,"prepend","signature",signOff(id));
    else if(legend)put(find('#af-wrapper [data-season-piece="flock"]')||legend,"after","closing-note",signOff(id));
    else put(all("#af-wrapper .content-container").at(-1)||overview,"after","signature-alone",signOff(id));
    break
   }
   }
  }else if(site==="standings"){
   const tabbar=find(".standings-page .standings-tabs");
   if(!tabbar)return;
   const boards=all(".standings-page .standings-controls");
   switch(i){
   case 0:{
    const width=w<=991.98?w-11.2:w-2*Math.max(8,Math.min(64,.2*w-192))-30;
    put(tabbar,"before","pennants",firstTrim(site,id,Math.max(250,width)));break
   }
   case 1:for(const row of boards)put(row,"after","race",relay(id));break;
   case 2:for(const row of boards)put(row,"append","cup",cup(id,w<415));break;
   case 3:for(const row of boards)put(row.querySelector(".standings-season-controls .dropdown"),"append","wrap",seasonGift(id));break;
   case 4:for(const row of boards){
    const table=row.parentNode.querySelector(".standings-scroll table");
    const cells=table&&Array.from(table.querySelectorAll("tbody:not(.collapse) > tr > td:first-child:not([colspan])")).slice(0,3);
    if(cells?.length===3)cells.forEach((cell,j)=>put(cell,"append","winner",fig(30,27,rankMark(id,j))));
    else if(table){
     const empty=table.querySelector("td[colspan] center, td[colspan]");
     if(empty)put(empty.querySelector("center")||empty,"append","empty-roost",chatHens(id));
     else put(row.parentNode.querySelector(".standings-scroll"),"after","short-roost",chatHens(id))
    }
   }break;
   case 5:{
    const footer=find(".apda-site-footer");
    if(footer)put(footer,"prepend","footer-choir",pepSection(id));
    else put(".standings-page","after","chorus-alone",singers(id));
    break
   }
   case 6:for(const row of boards){
    const table=row.parentNode.querySelector(".standings-scroll table");
    if(!table)continue;
    const headers=Array.from(table.querySelectorAll("thead th")).filter(h=>/^\d+$/.test(h.textContent.trim()));
    if(headers.length===5&&headers.every((h,i)=>h.textContent.trim()===String(i+1)))headers.forEach((h,j)=>put(h,"append","number-ring",fig(30,30,ringMark(id,j))));
    else put(row.parentNode.querySelector(".standings-scroll"),"after","five-links",forumChain(id))
   }break;
   case 7:put(find(".apda-site-footer")||find(".standings-page"),"append","wake",crew(id));break;
   case 8:for(const row of boards){
    const replay=row.querySelector(".watch-replay-btn");
    put(replay||row.querySelector(".standings-season-controls"),"prepend","watch",dial(id,true))
   }break;
   case 9:put(".standings-page .tab-content","after","final-score",varsityYear(id));break
   }
  }
 });
 return pieces
}
const holidayCSS=`
@media screen and (forced-colors:none){
[data-season-piece]{
 pointer-events:none!important;user-select:none!important;box-sizing:border-box;display:block;
 flex:none;line-height:0!important;font-size:0;position:relative;isolation:isolate;
 padding:0;margin:0;float:none
}
[data-season-piece]>svg{display:block!important;width:100%!important;height:100%!important;max-width:none!important;max-height:none!important;flex:none!important}
:is([data-theme="dark"],[data-darkmode="dark"]) [data-season-piece]{
 --deer:#dda67f;--post-ink:#d6e4f2;--pen-fine:#8cc6d7;--varsity:#f2c469;--varsity-outline:#75460d;--hen:#81bbe4;--hen-red:#ff6a6e;--wire:#65a585;--ivy:#4cab78;--note-ink:#f3c258;--year-ink:#ffdd8c;--hoop:#edb539
}
/* Home. The cover, both columns and the two parts of the lesson each
   have their own accents. The schedule and its filters still work normally. */
#apda-home .cover:has([data-season-piece]){position:relative;margin-bottom:9px}
#apda-home .cover:has([data-season-piece]) ~ .digest{padding-top:34px}
#apda-home [data-season-piece="lights"]{height:27px;width:100%}
#apda-home [data-season-piece="lights"]>svg{position:absolute;left:0;top:0;height:44px!important}
#apda-home [data-season-piece="campus"]{
 position:absolute;left:var(--x);width:var(--size);top:51px;transform:translateX(-50%)
}
#apda-home [data-season-piece="campus"]>svg{height:auto!important}
#apda-home [data-season-piece="journey"],#apda-home [data-season-piece="parcels"]{
 min-width:0;flex:1 1 0;margin-block:-6px;height:52px;align-self:flex-end
}
#apda-home [data-season-piece="journey"]>svg{max-width:150px!important;margin-inline:auto}
#apda-home [data-season-piece="parcels"]>svg{max-width:95px!important;margin:auto}
#apda-home .digest h2:has(~ [data-season-piece]){flex:none}
#apda-home [data-season-piece="roost"]{display:inline-block;width:78px;height:43px;vertical-align:middle;margin:-10px 0 -5px 14px}
#apda-home [data-season-piece="choir"]{width:0;height:0}
#apda-home [data-season-piece="choir"]>svg{position:absolute;top:4px;left:-1px;width:83px!important;height:54px!important}
#apda-home [data-season-piece="links"]{float:right;width:clamp(100px,12vw,145px);height:30px;margin:-4px 2px -5px 5px}
#apda-home:has([data-season-piece="lights"]) .recent:not(:has(.recap h4)){position:relative;padding-bottom:38px}
#apda-home .recent>[data-season-piece="links"]{position:absolute;bottom:4px;right:0;margin:0;float:none}
#apda-home [data-season-piece="speech-line"]{width:100%;margin:4px 0 0}
#apda-home [data-season-piece="speech-line"]>svg{height:auto!important}
#apda-home .speeches [data-season-piece]+ol{margin-top:2px}
#apda-home [data-season-piece="time"]{height:38px;margin-block:-4px;max-width:46px;min-width:0;flex:1 1 0;margin-left:auto}
#apda-home .tail [data-season-piece="time"]+a:last-child{margin-left:0}
#apda-home .tail:has([data-season-piece]){gap:5px}
#apda-home .cover:has(+[data-season-piece="first-light"]){border-bottom-color:transparent}
#apda-home [data-season-piece="first-light"]{--middle:164px;height:35px;margin:-21px auto -14px;display:flex;align-items:center;gap:8px}
#apda-home [data-season-piece="first-light"]>svg{width:var(--middle)!important}
#apda-home [data-season-piece="first-light"]::before,#apda-home [data-season-piece="first-light"]::after{content:"";height:1px;background:var(--rule);flex:1}
@media(max-width:810px){
 #apda-home .cover:has([data-season-piece]) ~ .digest{padding-top:22px}
 #apda-home [data-season-piece="campus"]{top:50px}
 #apda-home [data-season-piece="choir"]{display:inline-block;vertical-align:middle;width:112px;height:22px;margin:-5px 0 -3px 12px}
 #apda-home [data-season-piece="choir"]>svg{height:40px!important;width:110px!important;top:-10px}
 #apda-home .cover:has([data-season-piece]){margin-bottom:17px}
 #apda-home [data-season-piece="first-light"]{--middle:142px;height:32px;margin:-25px auto -7px}
 #apda-home [data-season-piece="speech-line"]{margin-inline:auto}
 #apda-home [data-season-piece="time"]{height:36px}
}
@media(min-width:600px){
 #apda-home [data-season-piece="lights"]{height:37px}
 #apda-home [data-season-piece="campus"]{top:61px}
}
@media(min-width:811px) and (max-width:1050px){
 #apda-home [data-season-piece="choir"]>svg{width:68px!important}
}
@media(max-width:368px){
 #apda-home .digest header:has([data-season-piece]){gap:4px}
 #apda-home [data-season-piece="roost"]{width:68px}
 #apda-home [data-season-piece="links"]{width:92px}
}
/* Forum. Keep the menu, unread indicators, category heading and search field. */
#af-wrapper [data-season-piece="evergreen"]{height:12px;position:relative}
#af-wrapper [data-season-piece="evergreen"]>svg{position:absolute;overflow:hidden!important;bottom:-.3px;left:0;height:31px!important}
#af-wrapper .title-element:has([data-season-piece="delivery"]){display:flex;align-items:center;gap:8px;height:auto;min-height:32px}
#af-wrapper .title-element:has([data-season-piece="delivery"]) .last-post-headline{order:1;flex-shrink:0}
#af-wrapper [data-season-piece="delivery"]{flex:1 1 10px;min-width:0;height:34px;margin:-5px 6px -2px 0}
#af-wrapper [data-season-piece="delivery"]>svg{max-width:126px!important;margin-left:auto}
#af-wrapper .forum-status:has(>[data-season-piece]){position:relative}
#af-wrapper .forum-status>[data-season-piece]{position:absolute;bottom:calc(50% + 14px);left:50%;transform:translateX(-50%)}
#af-wrapper .forum-status:has(>[data-season-piece="story"]){height:90px}
#af-wrapper .forum-status>[data-season-piece="story"]{width:41px;height:35px;margin-left:-4px;bottom:calc(50% + 9px)}
#af-wrapper .forum-status>[data-season-piece="perch"]{width:60px;height:22px;margin-left:-3px}
#af-wrapper .forum-status:has(>[data-season-piece])>i{position:relative;top:6px}
#af-wrapper .forum-status:has(>[data-season-piece="story"])>i{top:11px}
#af-wrapper [data-season-piece="story-alone"]{height:42px;width:48px}
#af-wrapper:has([data-season-piece="evergreen"]) .main-title-overview{position:relative;padding-right:clamp(130px,17vw,154px)}
#af-wrapper [data-season-piece="postmark"]{position:absolute;right:8px;top:50%;width:clamp(118px,16vw,142px);transform:translateY(-50%)}
#af-wrapper [data-season-piece="postmark"]>svg{height:auto!important}
#af-wrapper [data-season-piece="perch-alone"]{width:74px;height:39px;margin:5px auto}
#af-wrapper #statistics:has([data-season-piece="chorus"]){background:transparent}
#af-wrapper [data-season-piece="chorus"]{float:right;width:133px;height:32px;margin:-1px 6px 0 0;--note-ink:#ffdc79}
#af-wrapper [data-season-piece="chorus-alone"],.standings-page+[data-season-piece="chorus-alone"]{height:34px;width:109px;margin:4px 10px 0 auto}
#af-wrapper [data-season-piece="chain"]{float:right;display:block;width:110px;height:26px;margin:-2px calc(50% - 55px) 0 0}
#af-wrapper [data-season-piece="flock"]{display:flex;align-items:flex-end;gap:8px;height:42px;margin:0 auto 14px}
#af-wrapper [data-season-piece="flock"]>svg{width:min(226px,67%)!important}
#af-wrapper [data-season-piece="flock"]::before,#af-wrapper [data-season-piece="flock"]::after{content:"";height:3px;flex:1;margin-bottom:6px;background:repeating-linear-gradient(-55deg,#bd3942 0 7px,transparent 7px 12px,#267355 12px 19px,transparent 19px 24px)}
#af-wrapper:has([data-season-piece="evergreen"]) .content-container:not(:has(~ .content-container)) .forum:last-child .forum-stats{min-height:32px;line-height:32px}
#af-wrapper:has([data-season-piece="evergreen"]) .content-container:not(:has(~ .content-container)) .forum:last-child .forum-stats:not(:has([data-season-piece="post-time"]))::after{content:""}
#af-wrapper:has([data-season-piece="evergreen"]) .content-container:not(:has(~ .content-container)) .forum:last-child .forum-stats::after,
#af-wrapper [data-season-piece="post-time"]{display:inline-block;width:58px;height:32px;vertical-align:middle;margin:-3px 0 -2px 12px}
#af-wrapper [data-season-piece="clock-alone"]{width:30px;height:30px;margin:0 auto 0 8px}
#af-wrapper #read-unread>[data-season-piece="signature"]{height:43px;float:right;width:171px;margin:-9px 8px -11px 0}
#af-wrapper [data-season-piece="signature-alone"]{height:45px;width:170px;margin:2px 10px 6px auto}
#af-wrapper [data-season-piece="closing-note"]{height:42px;width:160px;margin:-6px 8px 10px auto}
@media(max-width:782px){
 #af-wrapper [data-season-piece="evergreen"]{height:19px}
 #af-wrapper [data-season-piece="postmark"]{width:clamp(115px,36vw,124px);right:4px}
 #af-wrapper [data-season-piece="chorus"]{width:120px;height:31px;margin:-1px 0 0 0}
 #af-wrapper [data-season-piece="delivery"]{margin-right:0}
 #af-wrapper [data-season-piece="chain"]{margin-right:calc(50% - 43.5px);width:87px}
}
/* Standings. Paint around the numbers and leave the ranking labels intact. */
.standings-page [data-season-piece="pennants"]{height:17px}
.standings-page [data-season-piece="pennants"]>svg{position:absolute;left:0;top:-24px;height:43px!important}
.standings-page [data-season-piece="race"]{height:8px;border-bottom:2px solid #92b8cd}
.standings-page [data-season-piece="race"]>svg{height:42px!important;width:150px!important;position:absolute;bottom:0;left:38%}
.standings-page:has([data-season-piece="pennants"]) .standings-controls{position:relative;min-height:48px}
.standings-page .standings-controls:has([data-season-piece="cup"]):not(:has(#expandAll)){column-gap:0}
.standings-page [data-season-piece="cup"]{order:-1;flex:none;align-self:center;margin:-10px 0 -10px 8px;width:clamp(41px,calc(100vw - 262px),86px)}
.standings-page [data-season-piece="cup"]>svg{height:auto!important}
/* Club standings have an extra Expand button. Reserve its final grid
   positions so a new trophy or watch never rewraps the controls. */
.standings-page:has([data-season-piece="pennants"]) #coty .standings-controls:not(:has([data-season-piece="cup"]))::before{content:"";order:-1;flex:none;aspect-ratio:114/88;margin-block:-10px}
.standings-page:has([data-season-piece="pennants"]) #coty .standings-controls::before,
.standings-page .standings-controls:has(#expandAll) [data-season-piece="cup"]{margin-left:6px;width:clamp(48px,10vw,70px)}
.standings-page [data-season-piece="wrap"]{position:absolute;top:-17px;right:-2px;width:54px;height:25px;z-index:1}
.standings-page .dropdown:has([data-season-piece="wrap"])>.dropdown-toggle{box-shadow:inset 0 2px #de3441,inset 0 3px #f5ca73}
.standings-page .standings-scroll th:has(>[data-season-piece="number-ring"]){position:relative}
.standings-page [data-season-piece="number-ring"]{position:absolute;left:calc(clamp(.12rem,2vw - 1.25rem,.65rem) + .28em);top:50%;width:31px;height:31px;transform:translate(-38%,-50%)}
.standings-page [data-season-piece="empty-roost"]{display:inline-block;width:61px;height:23px;margin:-3px 0 -2px 9px;vertical-align:middle}
.standings-page [data-season-piece="short-roost"]{width:68px;height:24px;margin:1px auto -25px 8px}
/* Tables with six markers or no numbered columns get a chain along
   the bottom edge. It stays separate from the league footer. */
.standings-page:has([data-season-piece="pennants"]) .tab-pane:not(#toty){position:relative;padding-bottom:26px}
.standings-page:has([data-season-piece="pennants"]) .tab-pane:not(#toty) .standings-scroll{border-bottom:1px solid #83a8c4}
.standings-page:has([data-season-piece="pennants"]) .tab-pane:not(#toty) .standings-scroll table{margin-bottom:0}
.standings-page [data-season-piece="five-links"]{position:absolute;right:5%;bottom:4px;height:24px;width:104px}
.standings-page #toty [data-season-piece="five-links"]{position:relative;right:auto;bottom:auto;margin:2px 5% 4px auto}
[data-season-piece="wake"]{height:44px;width:256px;margin:7px -7px 0 auto;max-width:94%}
.apda-site-footer:has([data-season-piece="footer-choir"]){position:relative}
.standings-page:has([data-season-piece="pennants"]) {margin-bottom:3.2rem}
.apda-site-footer [data-season-piece="footer-choir"]{position:absolute;top:-40px;left:calc(clamp(8px,20vw - 192px,64px) + 15px);height:40px;width:min(41vw,139px)}
.standings-page [data-season-piece="watch"]{width:35px;height:29px;margin:0 1px 0 0}
@media(max-width:991.98px){
 .apda-site-footer [data-season-piece="footer-choir"]{left:12px}
 .standings-page [data-season-piece="pennants"]{height:31px}
 .standings-page [data-season-piece="pennants"]>svg{top:-8px}
 .standings-page [data-season-piece="cup"]{margin-left:0;max-width:76px}
 .standings-page [data-season-piece="number-ring"]{width:2em;height:2em;font-size:inherit;left:50%;transform:translate(-50%,-50%)}
 .standings-page [data-season-piece="race"]>svg{left:34%}
 .standings-page [data-season-piece="watch"]{width:30px;height:27px}
}
@media(max-width:767.98px){
 .standings-page [data-season-piece="race"]{height:21px}
 .standings-page [data-season-piece="race"]>svg{left:calc(50% - 47px);height:27px!important;width:94px!important}
 .standings-page [data-season-piece="wrap"]{right:0}
 .standings-page [data-season-piece="watch"]{width:25px;height:25px;margin:0;right:4px}
 .standings-page .standings-season-controls:has([data-season-piece="watch"]) .watch-replay-btn{padding:0}
 .standings-page [data-season-piece="cup"]{width:clamp(38px,calc(100vw - 271px),69px)}
 .standings-page .standings-season-controls:has([data-season-piece="watch"]){flex:1;justify-content:flex-end;min-width:0}
 .standings-page .standings-controls:has(#expandAll) .standings-season-controls:has([data-season-piece="watch"]){flex:0 0 auto}
 .standings-page [data-season-piece="watch"]{flex-shrink:0}
 .standings-page .watch-replay-btn:has([data-season-piece="watch"]){white-space:normal}
 .standings-page:has([data-season-piece="pennants"]) #coty .standings-controls:not(:has([data-season-piece="cup"]))::before,
 .standings-page .standings-controls:has(#expandAll) [data-season-piece="cup"]{margin-left:auto;margin-block:0;max-width:61px}
 /* The club toolbar wraps on phones. Keep its controls level with the
    other tabs and leave Black Rod's native button gap intact. */
 .standings-page:has([data-season-piece="pennants"]) #coty .standings-season-controls{margin-block:5px}
 .standings-page:has([data-season-piece="pennants"]) #coty .watch-replay-btn{padding-inline:0}
 .standings-page:has([data-season-piece="pennants"]) #coty .watch-replay-btn:not(:has([data-season-piece="watch"]))::before{content:"";width:25px;flex:none}
}
/* The year closes the results in the space above the league footer. */
.standings-page td:has(>[data-season-piece="winner"]){position:relative;padding-right:33px!important}
.standings-page [data-season-piece="winner"]{position:absolute;right:1px;top:50%;transform:translateY(-50%);width:29px;height:28px}
.standings-page [data-season-piece="final-score"]{height:46px;margin:2px 0 -48px;display:flex;align-items:center;gap:14px}
.standings-page [data-season-piece="final-score"]>svg{width:186px!important}
.standings-page [data-season-piece="final-score"]::before,.standings-page [data-season-piece="final-score"]::after{content:"";flex:1;height:3px;border-block:1px solid #ce9e49}
.standings-page [data-season-piece="final-score"]::before{margin-left:160px}
.standings-page [data-season-piece="final-score"]::after{flex-grow:1.45}
@media(max-width:991.98px){
 .standings-page td:has(>[data-season-piece="winner"]){padding-right:26px!important}
 .standings-page [data-season-piece="winner"]{width:23px;height:23px;right:1px}
}
@media(max-width:767.98px){
 .standings-page td:has(>[data-season-piece="winner"]){padding-right:.25em!important}
 .standings-page [data-season-piece="winner"]{width:21px;height:20px;position:static;transform:none;margin:3px 0 0}
 .standings-page [data-season-piece="final-score"]{height:40px;margin:9px 0 -49px;gap:8px}
 .standings-page [data-season-piece="final-score"]>svg{width:min(47vw,159px)!important}
 .standings-page [data-season-piece="final-score"]::before{margin-left:min(46vw,157px)}
 .standings-page [data-season-piece="final-score"]::after{display:none}
}
@media(max-width:370px){
 .standings-page [data-season-piece="final-score"]::before{display:none}
 .standings-page [data-season-piece="final-score"]{justify-content:flex-end}
}
@media(max-width:344px){
 .standings-page:has([data-season-piece="pennants"]) #coty .watch-replay-btn,
 .standings-page .watch-replay-btn:has([data-season-piece="watch"]){font-size:12.5px}
 .standings-page:has([data-season-piece="pennants"]) #coty .watch-replay-btn:not(:has([data-season-piece="watch"]))::before{width:22px}
 .standings-page [data-season-piece="watch"]{width:22px;height:22px}
}
}
@media print,(forced-colors:active){
 [data-season-piece]{display:none!important}
}
`;

/* December 23 through January 1 all fall in EST. Re-check the league day
   when returning to a sleeping tab and on WordPress page navigation. */
const starts=DAYS.map((_,i)=>Date.parse(dateID(i)+"T00:00:00-05:00"));
const ends=Date.parse("2027-01-02T00:00:00-05:00");
const marker=Symbol.for("apda.december.2026");
if(!validCode(rotation)||Date.now()>=ends||window[marker])return;
window[marker]=true;
let container,activeSite,activeIds,style,lastKey,timer,redraw;
let items=[],lastCount=0;
function removeItems(){
 items.forEach(item=>item.remove());
 items=[];lastCount=0
}
function paintDecoration(){
 redraw=null;
 if(!container?.isConnected||!activeIds?.length)return;
 const w=document.documentElement.clientWidth;
 const token=[activeSite,w,...activeIds].join("/");
 if(!w)return;
 const intact=style?.isConnected&&items.length&&items.every(el=>el.isConnected);
 if(intact&&lastKey===token)return;
 // A new league day only appends its own artwork. A different page, a
 // changed viewport or removal by the host still needs a full redraw.
 const append=intact&&lastCount<activeIds.length&&lastKey===[activeSite,w,...activeIds.slice(0,lastCount)].join("/");
 if(!append)removeItems();
 if(!style?.isConnected){
  style=document.createElement("style");style.textContent=holidayCSS;
  document.head.append(style)
 }
 items.push(...installPieces(document,activeSite,activeIds,w,lastCount));
 lastCount=activeIds.length;
 lastKey=token
}
function resizeDecoration(){
 if(!container||redraw!=null)return;
 redraw=requestAnimationFrame(paintDecoration)
}
const measure=typeof ResizeObserver==="function"?new ResizeObserver(resizeDecoration):null;
function detach(){
 measure?.disconnect();
 if(redraw!=null){cancelAnimationFrame(redraw);redraw=null}
 removeItems();style?.remove();
 container=activeIds=activeSite=lastKey=style=null
}
function updateSeason(){
 clearTimeout(timer);
 const now=Date.now();
 if(now>=ends){
   detach();
   window.removeEventListener("pageshow",updateSeason);
   window.removeEventListener("resize",resizeDecoration);
   document.removeEventListener("visibilitychange",updateSeason);
   document.removeEventListener("apda:site-pjax-swapped",updateSeason);
   delete window[marker];return
 }
 const next=starts.find(t=>t>now)??ends;
 timer=setTimeout(updateSeason,Math.min(next-now,2147483647));
 const page=document.querySelector("#apda-home, #af-wrapper:has(.main-title-overview), .standings-page:has(.standings-controls)");
 const ids=page&&layersFor(now,rotation);
 if(!ids?.length||!document.querySelector(".apda-unified-nav")){detach();return}
 if(container!==page){
  detach();container=page;measure?.observe(document.documentElement);
  activeSite=page.id==="apda-home"?"home":page.id==="af-wrapper"?"forum":"standings"
 }
 activeIds=ids;paintDecoration()
}
if(document.readyState==="loading")document.addEventListener("DOMContentLoaded",updateSeason,{once:true});
else updateSeason();
window.addEventListener("pageshow",updateSeason);
window.addEventListener("resize",resizeDecoration,{passive:true});
document.addEventListener("visibilitychange",updateSeason);
document.addEventListener("apda:site-pjax-swapped",updateSeason);

})();
