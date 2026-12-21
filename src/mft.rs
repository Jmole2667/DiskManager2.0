// Experimental read-only MFT reader. Geometry + record 0 runlist are validated
// before reading. Split attribute lists, sparse MFT extents, malformed records
// and unsupported versions fail closed. This diagnostic counts records, not
// complete storage usage; the production analyser still uses native directory batches.
use std::io;
fn bad()->io::Error{io::Error::new(io::ErrorKind::InvalidData,"Unsupported or malformed NTFS metadata")}
fn u16_at(b:&[u8],o:usize)->io::Result<u16>{Ok(u16::from_le_bytes(b.get(o..o+2).ok_or_else(bad)?.try_into().map_err(|_|bad())?))}
fn u32_at(b:&[u8],o:usize)->io::Result<u32>{Ok(u32::from_le_bytes(b.get(o..o+4).ok_or_else(bad)?.try_into().map_err(|_|bad())?))}
fn u64_at(b:&[u8],o:usize)->io::Result<u64>{Ok(u64::from_le_bytes(b.get(o..o+8).ok_or_else(bad)?.try_into().map_err(|_|bad())?))}
#[derive(Debug,Clone,Copy)]
pub struct Geometry{pub sector:u64,pub cluster:u64,pub record:u64,pub total_clusters:u64,pub valid:u64,pub mft_lcn:u64}
pub fn geometry(b:&[u8])->io::Result<Geometry>{
    if b.len()<96{return Err(bad());}
    let g=Geometry{sector:u32_at(b,40)? as u64,cluster:u32_at(b,44)? as u64,record:u32_at(b,48)? as u64,total_clusters:u64_at(b,16)?,valid:u64_at(b,56)?,mft_lcn:u64_at(b,64)?};
    if !g.sector.is_power_of_two()||!(512..=65536).contains(&g.sector)||!g.cluster.is_power_of_two()||g.cluster<g.sector||g.cluster>2*1024*1024||
    !g.record.is_power_of_two()||!(512..=65536).contains(&g.record)||g.valid==0||g.valid%g.record!=0||g.valid>128*1024*1024*1024||
    g.mft_lcn>=g.total_clusters||g.total_clusters.checked_mul(g.cluster).is_none()||g.valid>g.total_clusters*g.cluster{
        return Err(bad());
    }
    Ok(g)
}
// NTFS 3.x update-sequence protection operates on 512-byte strides.
// Every sector trailer must match its update-sequence marker.
pub fn fixup(record:&mut[u8])->io::Result<()>{
    if record.len()<48||record.get(..4)!=Some(b"FILE"){return Err(bad());}
    let offset=u16_at(record,4)? as usize;let count=u16_at(record,6)? as usize;
    if offset<8||count!=record.len()/512+1||offset+2*count>record.len(){return Err(bad());}
    let tag=u16_at(record,offset)?;
    for i in 1..count{
        let end=i*512-2;
        if u16_at(record,end)?!=tag{return Err(bad());}
        let old=u16_at(record,offset+2*i)?.to_le_bytes();
        record[end..end+2].copy_from_slice(&old);
    }Ok(())
}
#[derive(Debug,Clone,Copy)]
pub struct Run{pub lcn:u64,pub clusters:u64}
fn unsigned(b:&[u8])->u64{let mut bytes=[0u8;8];bytes[..b.len()].copy_from_slice(b);u64::from_le_bytes(bytes)}
fn signed(b:&[u8])->i64{let mut bytes=[if b.last().copied().unwrap_or(0)&0x80!=0{255}else{0};8];bytes[..b.len()].copy_from_slice(b);i64::from_le_bytes(bytes)}
pub fn runs(b:&[u8],total_clusters:u64)->io::Result<Vec<Run>>{
    let mut pos=0;let mut last=0i64;let mut out=Vec::new();
    loop{
        let header=*b.get(pos).ok_or_else(bad)?;pos+=1;
        if header==0{break;}
        let n=(header&15)as usize;let m=(header>>4)as usize;
        if n==0||m==0||n>8||m>8{return Err(bad());} // MFT must not be sparse
        let len=unsigned(b.get(pos..pos+n).ok_or_else(bad)?);pos+=n;
        let delta=signed(b.get(pos..pos+m).ok_or_else(bad)?);pos+=m;
        last=last.checked_add(delta).ok_or_else(bad)?;
        if last<0||len==0||(last as u64).checked_add(len).ok_or_else(bad)?>total_clusters{return Err(bad());}
        out.push(Run{lcn:last as u64,clusters:len});
    }
    if out.is_empty(){return Err(bad());}
    Ok(out)
}
pub fn mft_runs(record:&mut[u8],g:Geometry)->io::Result<Vec<Run>>{
    fixup(record)?;
    if u16_at(record,22)?&1==0||u64_at(record,32)?!=0{return Err(bad());}
    let used=u32_at(record,24)? as usize;let mut off=u16_at(record,20)? as usize;
    if used>record.len()||off<48||off>=used{return Err(bad());}
    let mut found=None;
    while off<used{
        let r=&record[off..used];let typ=u32_at(r,0)?;
        if typ==u32::MAX{break;}
        let size=u32_at(r,4)? as usize;
        if size<24||size%8!=0||size>r.len(){return Err(bad());}
        let a=&r[..size];
        if typ==0x20{return Err(io::Error::other("MFT attribute-list extents not supported; use directory scanner"));}
        if typ==0x80&&a[9]==0{
            if found.is_some()||a[8]!=1||size<64||u16_at(a,12)?!=0||u64_at(a,16)?!=0{return Err(bad());}
            let start=u16_at(a,32)? as usize;
            if start<64||start>=size{return Err(bad());}
            let r=runs(&a[start..],g.total_clusters)?;
            let clusters=r.iter().try_fold(0u64,|x,y|x.checked_add(y.clusters)).ok_or_else(bad)?;
            if r[0].lcn!=g.mft_lcn||clusters.checked_mul(g.cluster).ok_or_else(bad)?<g.valid{return Err(bad());}
            found=Some(r);
        }off+=size;
    }
    found.ok_or_else(bad)
}
// Interpret only self-contained active base records. Attribute lists,
// compressed/sparse streams and malformed or ambiguous data remain unknown.
// These diagnostic sizes are not a substitute for live filesystem totals.
#[derive(Debug,Clone,Default)]
pub struct Metadata{
    pub names:Vec<Name>,pub logical:u64,pub allocated:u64,pub streams:u64,pub reparse:bool,
}
#[derive(Debug,Clone)]
pub struct Name{pub parent_reference:u64,pub namespace:u8,pub utf16:Vec<u16>}
pub fn metadata(record:&[u8])->io::Result<Metadata>{
    let flags=u16_at(record,22)?;
    if flags&1==0||u64_at(record,32)?!=0{return Err(bad());}
    let mut off=u16_at(record,20)? as usize;let used=u32_at(record,24)? as usize;
    if used>record.len()||off<48||off>=used{return Err(bad());}
    let mut meta=Metadata::default();let mut streams=std::collections::HashSet::new();let mut terminated=false;
    while off<used{
        let r=&record[off..used];let typ=u32_at(r,0)?;
        if typ==u32::MAX{terminated=true;break;}
        let size=u32_at(r,4)? as usize;if size<24||size%8!=0||size>r.len(){return Err(bad());}
        let a=&r[..size];let nonresident=a[8];let name_len=a[9]as usize;let name_off=u16_at(a,10)?as usize;
        if nonresident>1{return Err(bad());}
        if typ==0x20{return Err(bad());} // requires resolving external records first
        let resident=||->io::Result<&[u8]>{
            if nonresident!=0{return Err(bad());}
            let length=u32_at(a,16)?as usize;let start=u16_at(a,20)?as usize;
            if start<24{return Err(bad());}a.get(start..start.checked_add(length).ok_or_else(bad)?).ok_or_else(bad)
        };
        if typ==0x30{
            let v=resident()?;if v.len()<66{return Err(bad());}
            let chars=v[64]as usize;let namespace=v[65];if namespace>3||chars==0{return Err(bad());}
            let name=v.get(66..66+chars*2).ok_or_else(bad)?;
            if namespace!=2{meta.names.push(Name{parent_reference:u64_at(v,0)?,namespace,utf16:name.chunks_exact(2).map(|x|u16::from_le_bytes([x[0],x[1]])).collect()});}
            if u32_at(v,56)?&0x400!=0{meta.reparse=true;}
        }else if typ==0xc0{meta.reparse=true;}
        else if typ==0x80 {
            let name=if name_len==0{Vec::new()}else{
                let minimum=if nonresident==0{24}else{64};if name_off<minimum{return Err(bad());}
                a.get(name_off..name_off+2*name_len).ok_or_else(bad)?.to_vec()
            };
            if !streams.insert(name)||u16_at(a,12)?!=0{return Err(bad());}
            let (logical,allocated)=if nonresident==0{(resident()?.len()as u64,0)}else{
                if size<64||u64_at(a,16)?!=0||u16_at(a,32)?as usize>=size||u16_at(a,32)?<64{return Err(bad());}
                let allocated=u64_at(a,40)?;let logical=u64_at(a,48)?;
                if allocated<logical{return Err(bad());}(logical,allocated)
            };
            meta.logical=meta.logical.checked_add(logical).ok_or_else(bad)?;
            meta.allocated=meta.allocated.checked_add(allocated).ok_or_else(bad)?;meta.streams+=1;
        }
        off+=size;
    }
    if !terminated||meta.names.is_empty(){return Err(bad());}
    Ok(meta)
}
#[derive(Debug,Default,Clone,Copy)]
pub struct Summary{pub records:u64,pub active_files:u64,pub active_directories:u64,pub extension_records:u64,pub invalid_records:u64,pub bytes_read:u64,pub elapsed_ms:u128,pub known_file_records:u64,pub unknown_file_records:u64,pub diagnostic_logical:u64,pub diagnostic_allocated:u64}
impl Summary{
    pub fn inspect(&mut self,record:&mut[u8],slot:u64){
        self.records+=1;
        if record.iter().all(|b|*b==0){return;}
        if fixup(record).is_err(){self.invalid_records+=1;return;}
        let flags=u16_at(record,22).unwrap_or(0);
        if flags&1==0||slot<16{return;}
        if u64_at(record,32).unwrap_or(0)!=0{self.extension_records+=1;}
        else if flags&2!=0{self.active_directories+=1;}else{
            self.active_files+=1;
            if let Ok(m)=metadata(record){
                if !m.reparse&&m.streams>0{
                    self.known_file_records+=1;self.diagnostic_logical=self.diagnostic_logical.saturating_add(m.logical);
                    self.diagnostic_allocated=self.diagnostic_allocated.saturating_add(m.allocated);
                }else{self.unknown_file_records+=1;}
            }else{self.unknown_file_records+=1;}
        }
    }
}
#[cfg(test)]
mod tests{
    use super::*;
    #[test]fn self_contained_metadata(){
        // Post-fixup record with a FILE_NAME attribute and a 5-byte resident
        // unnamed stream. An external attribute list must be rejected.
        let mut r=vec![0u8;1024];r[20..22].copy_from_slice(&56u16.to_le_bytes());r[22..24].copy_from_slice(&1u16.to_le_bytes());
        let o=56; r[o..o+4].copy_from_slice(&0x30u32.to_le_bytes());r[o+4..o+8].copy_from_slice(&96u32.to_le_bytes());
        r[o+16..o+20].copy_from_slice(&68u32.to_le_bytes());r[o+20..o+22].copy_from_slice(&24u16.to_le_bytes());
        r[o+24+64]=1;r[o+24+65]=1;r[o+24+66]=b'a';
        let d=o+96;r[d..d+4].copy_from_slice(&0x80u32.to_le_bytes());r[d+4..d+8].copy_from_slice(&32u32.to_le_bytes());
        r[d+16..d+20].copy_from_slice(&5u32.to_le_bytes());r[d+20..d+22].copy_from_slice(&24u16.to_le_bytes());
        let end=d+32;r[end..end+4].copy_from_slice(&u32::MAX.to_le_bytes());r[24..28].copy_from_slice(&((end+4)as u32).to_le_bytes());
        let m=metadata(&r).unwrap();assert_eq!(m.logical,5);assert_eq!(m.allocated,0);assert_eq!(m.names[0].utf16,vec![97]);
        r[d..d+4].copy_from_slice(&0x20u32.to_le_bytes());assert!(metadata(&r).is_err());
    }
    #[test]fn negative_delta_and_bounds(){
        let r=runs(&[0x11,3,10,0x11,2,0xfe,0],20).unwrap();
        assert_eq!(r[1].lcn,8);assert_eq!(r[1].clusters,2);
        assert!(runs(&[0x11,3,19,0],20).is_err());assert!(runs(&[0x01,3,0],20).is_err());
    }
    #[test]fn fixup_torn_record(){
        let mut b=vec![0u8;1024];b[..4].copy_from_slice(b"FILE");b[4..6].copy_from_slice(&48u16.to_le_bytes());b[6..8].copy_from_slice(&3u16.to_le_bytes());b[48..54].copy_from_slice(&[1,2,3,4,5,6]);b[510..512].copy_from_slice(&[1,2]);b[1022..1024].copy_from_slice(&[1,2]);
        let mut broken=b.clone();broken[510]=9;assert!(fixup(&mut broken).is_err());
        fixup(&mut b).unwrap();assert_eq!(&b[510..512],&[3,4]);assert_eq!(&b[1022..],&[5,6]);
    }
}
