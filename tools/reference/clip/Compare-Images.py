"""Strict independent input/vector comparison. All paths are explicit/owned."""
import argparse,hashlib,json,math,struct
from pathlib import Path
p=argparse.ArgumentParser();p.add_argument("reference_inputs",type=Path);p.add_argument("rust_inputs",type=Path);p.add_argument("reference_vectors",type=Path);p.add_argument("rust_vectors",type=Path);p.add_argument("output",type=Path);a=p.parse_args()
def read(path):return json.loads(path.read_text(encoding="utf8"))
reference=read(a.reference_inputs);rust=read(a.rust_inputs);assert len(reference)==len(rust)
inputs=[];exceptions=[]
for x,y in zip(reference,rust):
 assert x["source"]==y["source"]
 if "error" in x:exceptions.append({"name":Path(x["source"]).name,"reference_error":x["error"],"rust_error":y.get("error")});continue
 left=(a.reference_inputs.parent/x["file"]).read_bytes();right=(a.rust_inputs.parent/y["file"]).read_bytes();assert len(left)==len(right)==150528*4
 assert hashlib.sha256(left).hexdigest()==x["sha256"].lower()
 inputs.append({"name":Path(x["source"]).name,"different_f32":sum(i!=j for i,j in zip(struct.unpack("<150528I",left),struct.unpack("<150528I",right)))})
rv=read(a.reference_vectors)["results"];uv=read(a.rust_vectors)["results"];assert len(rv)==len(uv)==len(inputs);vectors=[]
for x,y in zip(rv,uv):
 assert x["query"]==y["query"]
 l=x["embedding"];r=y["embedding"];assert len(l)==len(r)==len(x["quantized"])==len(y["quantized"])==512;assert all(math.isfinite(v) for v in l+r)
 vectors.append({"name":Path(x["query"]).name,"different_f32":sum(struct.pack("<f",i)!=struct.pack("<f",j) for i,j in zip(l,r)),"different_quantized":sum(i!=j for i,j in zip(x["quantized"],y["quantized"]))})
report={"inputs":inputs,"vectors":vectors,"reference_exceptions":exceptions};a.output.write_text(json.dumps(report,indent=2),encoding="utf8");print(f"Strict inputs={len(inputs)}, vectors={len(vectors)}, retained reference failures={len(exceptions)}")
assert all(x["different_f32"]==0 for x in inputs+vectors);assert all(x["different_quantized"]==0 for x in vectors)
