# the two failing questions, on real files with relationships, against figures made here. BIN FROM TO DIR
import pyarrow as pa,pyarrow.parquet as pq,random,csv,json,subprocess,sys,math,os,datetime as dt
B=sys.argv[1];D=os.path.abspath(sys.argv[4]).replace(chr(92),'/');os.makedirs(D,exist_ok=True);bad=n=0
RG=[100]
def table(name,cols,types):
    return {"command":"table.import","params":{"name":name,"data_root":D,"m":f'let S=Parquet.Document(File.Contents("{D}/{name}.parquet")),T=Table.TransformColumnTypes(S,{{'+','.join(f'{{"{c}",{t}}}' for c,t in zip(cols,types))+'}) in T'}}
def write(name,cols,rows):
    K={'Date':pa.date32(),'Month':pa.int64(),'Id':pa.int64(),'Prod':pa.int64(),'Qty':pa.int64(),'Price':pa.float64(),'Amount':pa.float64(),'Weight':pa.float64(),'Cat':pa.string(),'Tag':pa.string(),'Paid':pa.bool_()}
    def v(c,x):return x if x is None else float(x) if c=='Weight' else x=='true' if c=='Paid' else x
    pq.write_table(pa.table({c:pa.array([v(c,r[i]) for r in rows],K[c]) for i,c in enumerate(cols)}),f'{D}/{name}.parquet',row_group_size=RG[0],use_dictionary=RG[0]%2==0)
def rel(a,b,c,d):return {"command":"relationship.add","params":{"from":f"{a}[{b}]","to":f"{c}[{d}]"}}
for seed in range(int(sys.argv[2]),int(sys.argv[3])):
    r=random.Random(seed);rows=r.choice([125000,140000,140001,200000,400000]);bl=r.choice([0,.05,.3]);big=r.random()<.4
    b=lambda v:None if r.random()<bl else v
    d0=dt.date(1900,1,10);days=r.choice([60,130,400]);kind=r.choice([7,1024])
    cal=[(d0+dt.timedelta(i),) for i in range(days)];cal=[(d,d.month) for d,in cal]
    P=r.choice([5,24]);prod=[(i*3-6,r.choice('abc'),r.randrange(100,99999)/100) for i in range(P)]
    s=[(d0+dt.timedelta(r.randrange(days)),r.randrange(P)*3-6,b(r.randrange(-3,40)*(10**11 if big else 1)),b(r.randrange(1,10**6)/100),b(r.randrange(1<<30)/kind-5e5),b(r.choice(['ab','xa','zz','A'])),r.choice(['true','false'])) for _ in range(rows)]
    RG[0]=r.choice([100,101,1000,5001,20000,70000,1000000])
    write('Cal',['Date','Month'],cal);write('Prod',['Id','Cat','Price'],prod)
    write('Sales',['Date','Prod','Qty','Amount','Weight','Tag','Paid'],[(a,p,q,m,None if w is None else repr(w),t,y) for a,p,q,m,w,t,y in s])
    qs=['EVALUATE SUMMARIZECOLUMNS(Cal[Month], TREATAS({1,2,3},Cal[Month]), "v", SUM(Sales[Weight]))','EVALUATE SUMMARIZECOLUMNS(Sales[Paid], "v", MAXX(FILTER(Sales, (0 = Sales[Qty] || Sales[Qty] <= Sales[Weight])), ((0 + Sales[Weight]) * (VAR a = Sales[Amount] VAR b = RELATED(Prod[Price]) RETURN a * b + a))))','EVALUATE SUMMARIZECOLUMNS(Cal[Date], FILTER(KEEPFILTERS(VALUES(Sales[Tag])), SEARCH("a", Sales[Tag], 1, 0) >= 1), "v", SUMX(VALUES(Prod[Id]), VAR m = CALCULATE(AVERAGE(Sales[Weight])) RETURN CALCULATE(DISTINCTCOUNT(Sales[Qty]), Sales[Weight] > m)))']
    k=r.randrange(3)
    c=[table('Cal',['Date','Month'],['type date','Int64.Type']),table('Prod',['Id','Cat','Price'],['Int64.Type','type text','Currency.Type']),table('Sales',['Date','Prod','Qty','Amount','Weight','Tag','Paid'],['type date','Int64.Type','Int64.Type','Currency.Type','type number','type text','type logical']),rel('Sales','Date','Cal','Date'),rel('Sales','Prod','Prod','Id'),{"command":"model.refresh","params":{}},{"command":"dax.evaluate","params":{"query":qs[k]}}]
    json.dump(c,open(D+'/c.json','w'))
    subprocess.run([B,'new-project',D+f'/p{seed}','M'],capture_output=True);o=subprocess.run([B,'run','--open',D+f'/p{seed}/M.pbip','--file',D+'/c.json'],capture_output=True,text=True);j=json.loads(o.stdout)
    if j.get('error'):print(j['error'][:600]);sys.exit(1)
    res=j['results'][-1];res=res.get('result',res);got=res['results'][0]['rows'];got={list(x.values())[0]:x.get('[v]') for x in got}
    pr={i:p for i,_,p in prod};want={}
    if k==0:
        for m in (1,2,3):
            g=[x[4] for x in s if x[0].month==m and x[4] is not None]
            if g:want[m]=math.fsum(g)
    elif k==1:
        for y in ('true','false'):
            g=[]
            for a,p,q,m,w,t,yy in s:
                if yy!=y:continue
                if (q or 0)==0 or q<=(w or 0):
                    v=(0+w if w is not None else 0)*((m*round(pr[p],4)+m) if m is not None else 0);g.append(v if m is not None else 0)
            want[y=='true']=max(g)
    else:
        g={}
        for a,p,q,m,w,t,yy in s:
            if t and 'a' in t.lower():g.setdefault((a,p),[]).append((q,w))
        for (a,p),x in g.items():
            ws=[w for _,w in x if w is not None];mean=math.fsum(ws)/len(ws) if ws else 0
            e=len({q for q,w in x if (w or 0)>mean})
            if e:want[a.isoformat()+'T00:00:00']=want.get(a.isoformat()+'T00:00:00',0)+e
    n+=1;tol=1e-6 if k==1 else 1e-8
    e=[m for m in set(want)|set(got) if (got.get(m) is None)!=(want.get(m) is None) or got.get(m) is not None and abs(got[m]-want[m])>tol*max(1,abs(want[m]))]
    if e:bad+=1;print('WRONG',seed,RG[0],rows,bl,big,kind,k,len(e),'of',len(want),{m:(want.get(m),got.get(m)) for m in e[:3]},flush=True)
print(n,'asked',bad,'wrong');sys.exit(bad>0 or n!=int(sys.argv[3])-int(sys.argv[2]))
