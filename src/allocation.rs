// Read-only logical cluster allocation map. These are LCNs visible to the
// filesystem, not physical NAND locations or a file fragmentation report.
use std::io;
const BINS:usize=256;
#[derive(Debug,Clone,Default)]
pub struct Bin{pub clusters:u64,pub allocated:u64}
#[derive(Debug,Clone)]
pub struct Map{pub total:u64,pub bins:Vec<Bin>,pub elapsed_ms:u128}
fn bad()->io::Error{io::Error::new(io::ErrorKind::InvalidData,"Invalid volume bitmap")}
fn field(b:&[u8],o:usize)->io::Result<u64>{let n=i64::from_le_bytes(b.get(o..o+8).ok_or_else(bad)?.try_into().unwrap());u64::try_from(n).map_err(|_|bad())}
impl Map{
    pub fn from_first(b:&[u8])->io::Result<Self>{
        let start=field(b,0)?;let total=field(b,8)?;
        if start!=0||total==0{return Err(bad());}
        Ok(Self{total,bins:vec![Bin::default();BINS],elapsed_ms:0})
    }
    pub fn add(&mut self,b:&[u8],cursor:u64)->io::Result<u64>{
        let start=field(b,0)?;let remaining=field(b,8)?;
        if start>cursor||start.checked_add(remaining)!=Some(self.total)||cursor>=self.total{return Err(bad());}
        let bitmap=b.get(16..).ok_or_else(bad)?;
        let end=start.checked_add((bitmap.len() as u64).saturating_mul(8).min(remaining)).ok_or_else(bad)?;
        if end<=cursor{return Err(bad());}
        // Process byte/word popcounts through each bin; count only the requested range.
        let width=self.total.div_ceil(BINS as u64);let mut pos=cursor;
        while pos<end{
            let idx=(pos/width)as usize;let stop=end.min((idx as u64+1).saturating_mul(width));
            let mut bits=pos-start;let limit=stop-start;let mut allocated=0u64;
            while bits<limit&&bits%8!=0{allocated+=((bitmap[(bits/8)as usize]>>(bits%8))&1)as u64;bits+=1;}
            let full_end=limit/8;
            if bits/8<full_end{
                let bytes=&bitmap[(bits/8)as usize..full_end as usize];
                let mut words=bytes.chunks_exact(8);
                for word in &mut words{allocated+=u64::from_le_bytes(word.try_into().unwrap()).count_ones()as u64;}
                allocated+=words.remainder().iter().map(|b|b.count_ones()as u64).sum::<u64>();
                bits=full_end*8;
            }
            while bits<limit{allocated+=((bitmap[(bits/8)as usize]>>(bits%8))&1)as u64;bits+=1;}
            let cell=self.bins.get_mut(idx).ok_or_else(bad)?;cell.clusters+=stop-pos;cell.allocated+=allocated;pos=stop;
        }
        Ok(end)
    }
}
#[cfg(test)]
mod tests{
    use super::*;
    fn packet(start:i64,remaining:i64,b:&[u8])->Vec<u8>{[start.to_le_bytes().as_slice(),remaining.to_le_bytes().as_slice(),b].concat()}
    #[test]fn partial_rounded_and_tail(){
        let first=packet(0,19,&[0xff,0x01]);let mut m=Map::from_first(&first).unwrap();assert_eq!(m.add(&first,0).unwrap(),16);
        let next=packet(8,11,&[0x01,0xff]);assert_eq!(m.add(&next,16).unwrap(),19);
        assert_eq!(m.bins.iter().map(|b|b.clusters).sum::<u64>(),19);assert_eq!(m.bins.iter().map(|b|b.allocated).sum::<u64>(),12);
        assert!(m.add(&packet(19,1,&[0]),18).is_err());assert!(m.add(&packet(0,19,&[]),0).is_err());
    }
    #[test]fn popcount_across_boundaries(){
        let data=vec![0xaa;123];let b=packet(0,984,&data);let mut m=Map::from_first(&b).unwrap();m.add(&b,0).unwrap();
        assert_eq!(m.bins.iter().map(|b|b.allocated).sum::<u64>(),492);
    }
}
