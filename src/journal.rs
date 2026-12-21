// USN is a change/identity index, not a file-size source. Never create, delete,
// resize or write a journal. Future incremental size updates must requery the
// corresponding files/records, validate directory changes and reconcile totals.
use std::io;
#[derive(Debug,Clone,Copy,PartialEq,Eq,serde::Serialize,serde::Deserialize)]
pub struct Checkpoint{pub id:u64,pub first:i64,pub next:i64,pub lowest_valid:i64}
impl Checkpoint{
    pub fn can_resume(self,live:Self)->bool{
        self.id==live.id&&self.next>=live.first.max(live.lowest_valid)&&self.next<=live.next
    }
}
#[derive(Debug,Clone)]
pub struct Record{pub file:[u8;16],pub parent:[u8;16],pub usn:i64,pub reason:u32,pub attributes:u32,pub name:Vec<u16>}
fn bad()->io::Error{io::Error::new(io::ErrorKind::InvalidData,"Invalid or unsupported USN data")}
fn u16_at(b:&[u8],o:usize)->io::Result<u16>{Ok(u16::from_le_bytes(b.get(o..o+2).ok_or_else(bad)?.try_into().map_err(|_|bad())?))}
fn u32_at(b:&[u8],o:usize)->io::Result<u32>{Ok(u32::from_le_bytes(b.get(o..o+4).ok_or_else(bad)?.try_into().map_err(|_|bad())?))}
fn u64_at(b:&[u8],o:usize)->io::Result<u64>{Ok(u64::from_le_bytes(b.get(o..o+8).ok_or_else(bad)?.try_into().map_err(|_|bad())?))}
pub fn checkpoint(b:&[u8])->io::Result<Checkpoint>{
    if b.len()<56{return Err(bad());}
    let c=Checkpoint{id:u64_at(b,0)?,first:u64_at(b,8)? as i64,next:u64_at(b,16)? as i64,lowest_valid:u64_at(b,24)? as i64};
    if c.first<0||c.lowest_valid<0||c.next<c.first.max(c.lowest_valid){return Err(bad());}Ok(c)
}
pub fn parse(b:&[u8])->io::Result<(u64,Vec<Record>)>{
    let next=u64_at(b,0)?;let mut off=8usize;let mut records=Vec::new();
    while off<b.len(){
        let remaining=&b[off..];let len=u32_at(remaining,0)? as usize;
        if len==0||len%8!=0||len>remaining.len(){return Err(bad());}
        let r=&remaining[..len];let version=u16_at(r,4)?;
        let(size,ids,usn,reason,attrs,name_len,name_offset)=match version{
            2=>(60,8,24,40,52,56,58),3=>(76,16,40,56,68,72,74),_=>return Err(bad())
        };
        if r.len()<size{return Err(bad());}
        let mut file=[0u8;16];let mut parent=[0u8;16];
        file[..ids].copy_from_slice(&r[8..8+ids]);parent[..ids].copy_from_slice(&r[8+ids..8+2*ids]);
        let nl=u16_at(r,name_len)? as usize;let no=u16_at(r,name_offset)? as usize;
        if no<size||nl%2!=0{return Err(bad());}
        let name=r.get(no..no.checked_add(nl).ok_or_else(bad)?).ok_or_else(bad)?.chunks_exact(2).map(|x|u16::from_le_bytes([x[0],x[1]])).collect();
        records.push(Record{file,parent,usn:u64_at(r,usn)? as i64,reason:u32_at(r,reason)?,attributes:u32_at(r,attrs)?,name});
        off+=len;
    }
    Ok((next,records))
}
#[cfg(test)]
mod tests{
    use super::*;
    #[test]fn journal_reset_and_wrap(){
        let a=Checkpoint{id:1,first:0,next:100,lowest_valid:0};assert!(a.can_resume(Checkpoint{id:1,next:110,..a}));
        assert!(!a.can_resume(Checkpoint{id:2,..a}));assert!(!a.can_resume(Checkpoint{id:1,first:101,next:110,..a}));
    }
    #[test]fn v2_bounds(){
        let mut b=[0u8;72];b[..8].copy_from_slice(&100u64.to_le_bytes());let r=&mut b[8..];r[..4].copy_from_slice(&64u32.to_le_bytes());r[4..6].copy_from_slice(&2u16.to_le_bytes());
        r[8]=3;r[16]=5;r[56..58].copy_from_slice(&2u16.to_le_bytes());r[58..60].copy_from_slice(&60u16.to_le_bytes());r[60]=b'a';
        let(n,v)=parse(&b).unwrap();assert_eq!(n,100);assert_eq!(v[0].file[0],3);assert_eq!(v[0].name,vec![97]);
        assert!(parse(&b[..71]).is_err());
        b[12]=4;assert!(parse(&b).is_err());
    }
}
