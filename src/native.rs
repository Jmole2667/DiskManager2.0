// All device handles are opened read-only or without requested data access.
// No disk-modifying IOCTL or storage write operation is exposed by this module.
use crate::model::*;
use std::{collections::BTreeSet, ffi::c_void, io, os::windows::ffi::OsStrExt, path::Path, ptr, time::Instant};
type Handle = *mut c_void;
const INVALID: Handle = -1isize as Handle;
const GENERIC_READ:u32=0x80000000;
const SHARE:u32=1|2|4;
const OPEN_EXISTING:u32=3;
const IOCTL_DISK_GET_DRIVE_LAYOUT_EX:u32=0x00070050;
const IOCTL_DISK_GET_LENGTH_INFO:u32=0x0007405c;
const IOCTL_STORAGE_QUERY_PROPERTY:u32=0x002d1400;
const IOCTL_VOLUME_GET_VOLUME_DISK_EXTENTS:u32=0x00560000;

#[link(name="kernel32")]
extern "system" {
    fn CreateFileW(name:*const u16,access:u32,share:u32,security:*mut c_void,creation:u32,flags:u32,template:Handle)->Handle;
    fn CloseHandle(handle:Handle)->i32;
    fn SetThreadErrorMode(mode:u32,old:*mut u32)->i32;
    fn DeviceIoControl(handle:Handle,code:u32,input:*const c_void,input_len:u32,output:*mut c_void,output_len:u32,returned:*mut u32,overlapped:*mut c_void)->i32;
    fn QueryDosDeviceW(name:*const u16,target:*mut u16,max:u32)->u32;
    fn FindFirstVolumeW(name:*mut u16,len:u32)->Handle;
    fn FindNextVolumeW(handle:Handle,name:*mut u16,len:u32)->i32;
    fn FindVolumeClose(handle:Handle)->i32;
    fn GetVolumePathNamesForVolumeNameW(volume:*const u16,paths:*mut u16,len:u32,required:*mut u32)->i32;
    fn GetVolumeInformationW(root:*const u16,label:*mut u16,label_len:u32,serial:*mut u32,max_comp:*mut u32,flags:*mut u32,fs:*mut u16,fs_len:u32)->i32;
    fn GetDiskFreeSpaceExW(root:*const u16,available:*mut u64,total:*mut u64,free:*mut u64)->i32;
}
struct Device(Handle);
impl Drop for Device {fn drop(&mut self){unsafe{CloseHandle(self.0);}}}
// Suppress removable-drive critical error dialog on worker threads.
struct ErrorMode(Option<u32>);
impl ErrorMode {
    fn quiet()->Self {
        let mut old=0u32;
        if unsafe{SetThreadErrorMode(1,&mut old)} !=0 {Self(Some(old))}else{Self(None)}
    }
}
impl Drop for ErrorMode {fn drop(&mut self){if let Some(old)=self.0{unsafe{SetThreadErrorMode(old,ptr::null_mut());}}}}
struct VolumeFind(Handle);
impl Drop for VolumeFind {fn drop(&mut self){unsafe {FindVolumeClose(self.0);}}}
fn wide(s:&str)->Vec<u16>{Path::new(s).as_os_str().encode_wide().chain(Some(0)).collect()}
fn from_wide(w:&[u16])->String {String::from_utf16_lossy(&w[..w.iter().position(|x|*x==0).unwrap_or(w.len())])}
fn multistring(w:&[u16])->Vec<String>{w.split(|x|*x==0).take_while(|x|!x.is_empty()).map(String::from_utf16_lossy).collect()}
fn open(path:&str,access:u32)->io::Result<Device>{
    let path=wide(path);
    let h=unsafe{CreateFileW(path.as_ptr(),access,SHARE,ptr::null_mut(),OPEN_EXISTING,0,ptr::null_mut())};
    if h==INVALID{Err(io::Error::last_os_error())}else{Ok(Device(h))}
}
fn ioctl(dev:&Device,code:u32,input:&[u8],initial:usize)->io::Result<Vec<u8>>{
    let mut size=initial.max(64);
    loop{
        let mut out=vec![0u8;size];let mut n=0u32;
        let p=if input.is_empty(){ptr::null()}else{input.as_ptr().cast()};
        let ok=unsafe{DeviceIoControl(dev.0,code,p,input.len() as u32,out.as_mut_ptr().cast(),size as u32,&mut n,ptr::null_mut())};
        if ok!=0{
            if (n as usize)>size{return Err(io::Error::new(io::ErrorKind::InvalidData,"invalid output size"));}
            out.truncate(n as usize);return Ok(out);
        }
        let e=io::Error::last_os_error();
        if matches!(e.raw_os_error(),Some(122|234)) && size<16*1024*1024{size*=2;continue;}
        return Err(e);
    }
}
fn physical_numbers()->io::Result<BTreeSet<u32>>{
    let mut size=32768;
    loop{
        let mut out=vec![0u16;size];
        let n=unsafe{QueryDosDeviceW(ptr::null(),out.as_mut_ptr(),size as u32)};
        if n>0{
            return Ok(multistring(&out[..n as usize]).into_iter().filter_map(|s|s.strip_prefix("PhysicalDrive")?.parse().ok()).collect());
        }
        let e=io::Error::last_os_error();if e.raw_os_error()==Some(122)&&size<2_000_000{size*=2;}else{return Err(e);}
    }
}
fn volume_names()->io::Result<Vec<String>>{
    let mut name=vec![0u16;1024];
    let h=unsafe{FindFirstVolumeW(name.as_mut_ptr(),name.len() as u32)};
    if h==INVALID{return Err(io::Error::last_os_error());}
    let h=VolumeFind(h);let mut out=vec![from_wide(&name)];
    loop {
        if unsafe{FindNextVolumeW(h.0,name.as_mut_ptr(),name.len() as u32)}==0{
            let e=io::Error::last_os_error();if e.raw_os_error()==Some(18){break;}return Err(e);
        }
        out.push(from_wide(&name));
    }
    Ok(out)
}
fn mounts(id:&[u16])->Vec<String>{
    let mut paths=vec![0u16;1024];let mut required=0u32;
    loop{
        let ok=unsafe{GetVolumePathNamesForVolumeNameW(id.as_ptr(),paths.as_mut_ptr(),paths.len() as u32,&mut required)};
        if ok!=0{return multistring(&paths);}
        if required as usize>paths.len() && required<1024*1024{paths.resize(required as usize,0);}else{return Vec::new();}
    }
}
fn query_volume(id:String)->Volume{
    let _quiet=ErrorMode::quiet();
    let w=wide(&id);let mounts=mounts(&w);
    let mut label=vec![0u16;261];let mut fs=vec![0u16;261];
    let valid=unsafe{GetVolumeInformationW(w.as_ptr(),label.as_mut_ptr(),261,ptr::null_mut(),ptr::null_mut(),ptr::null_mut(),fs.as_mut_ptr(),261)}!=0;
    let(mut available,mut total,mut free)=(0u64,0u64,0u64);
    let capacity=unsafe{GetDiskFreeSpaceExW(w.as_ptr(),&mut available,&mut total,&mut free)}!=0;
    let extents=open(id.trim_end_matches('\\'),0).ok().and_then(|d|ioctl(&d,IOCTL_VOLUME_GET_VOLUME_DISK_EXTENTS,&[],1024).ok()).and_then(|b|parse_extents(&b).ok()).unwrap_or_default();
    Volume{id,mounts,label:if valid{from_wide(&label)}else{String::new()},filesystem:if valid{from_wide(&fs)}else{"Unknown".into()},total:capacity.then_some(total),free:capacity.then_some(free),extents}
}
fn query_disk(number:u32)->Disk{
    let _quiet=ErrorMode::quiet();
    let mut disk=Disk{number,model:format!("Physical drive {number}"),..Default::default()};
    let path=format!(r"\\.\PhysicalDrive{}",number);
    let dev=match open(&path,GENERIC_READ).or_else(|_|open(&path,0)){
        Ok(d)=>d,Err(e)=>{disk.error=Some(e.to_string());return disk;}
    };
    // Query may work with zero requested data access when read access is denied.
    if let Some(model)=ioctl(&dev,IOCTL_STORAGE_QUERY_PROPERTY,&[0u8;12],4096).ok().and_then(|b|parse_model(&b)){disk.model=model;}
    if let Some(length)=ioctl(&dev,IOCTL_DISK_GET_LENGTH_INFO,&[],64).ok().and_then(|b|parse_length(&b)){disk.length=length;}
    if disk.length==0{
        // DISK_GEOMETRY_EX exposes DiskSize through an any-access query.
        if let Some(length)=ioctl(&dev,0x000700a0,&[],1024).ok().and_then(|b|b.get(24..32).and_then(|v|v.try_into().ok()).map(u64::from_le_bytes)){
            if length<=i64::MAX as u64{disk.length=length;}
        }
    }
    match ioctl(&dev,IOCTL_DISK_GET_DRIVE_LAYOUT_EX,&[],4096){
        Ok(bytes)=>match parse_layout(&bytes){Ok(v)=>{disk.partitions=v;disk.layout_known=true;},Err(e)=>disk.error=Some(e.into())},
        Err(e)=>disk.error=Some(format!("Partition layout unavailable: {e}")),
    };
    disk
}
pub fn inventory()->Snapshot{
    // Independent bounded pool keeps refresh responsive while a space scan runs.
    match rayon::ThreadPoolBuilder::new().num_threads(4).build(){
        Ok(pool)=>pool.install(inventory_inner),
        Err(e)=>Snapshot{warnings:vec![format!("Inventory worker pool: {e}")],..Default::default()},
    }
}
fn inventory_inner()->Snapshot{
    use rayon::prelude::*;
    let started=Instant::now();let mut warnings=Vec::new();
    let mut numbers=match physical_numbers(){Ok(n)=>n,Err(e)=>{warnings.push(format!("Physical drive discovery: {e}"));BTreeSet::new()}};
    let ids=match volume_names(){Ok(v)=>v,Err(e)=>{warnings.push(format!("Volume discovery: {e}"));Vec::new()}};
    let volumes:Vec<Volume>=ids.into_par_iter().map(query_volume).collect();
    numbers.extend(volumes.iter().flat_map(|v|v.extents.iter().map(|e|e.disk)));
    let disks:Vec<Disk>=numbers.into_iter().collect::<Vec<_>>().into_par_iter().map(query_disk).collect();
    Snapshot{disks,volumes,elapsed_ms:started.elapsed().as_millis(),warnings}
}

// Fetch device health only on request, separately from startup inventory.
// The storage protocol query is read-only and never sends arbitrary NVMe commands.
pub fn health(number:u32)->crate::health::Health{
    use crate::health::{Health,nvme_log,temperature};
    let _quiet=ErrorMode::quiet();
    let path=format!(r"\\.\PhysicalDrive{}",number);
    let dev=match open(&path,0).or_else(|_|open(&path,GENERIC_READ)){
        Ok(d)=>d,Err(e)=>return Health{number,error:Some(e.to_string()),..Default::default()}
    };
    // STORAGE_DEVICE_DESCRIPTOR.BusType at offset 28, BusTypeNvme = 17.
    let nvme=ioctl(&dev,IOCTL_STORAGE_QUERY_PROPERTY,&[0u8;12],4096).ok()
        .and_then(|b|b.get(28..32).and_then(|v|v.try_into().ok()).map(u32::from_le_bytes))==Some(17);
    let mut result=Health{number,..Default::default()};
    if nvme{
        // STORAGE_PROPERTY_QUERY + STORAGE_PROTOCOL_SPECIFIC_DATA + 512-byte SMART log.
        let mut request=vec![0u8;560];
        for (o,v)in [(0,50u32),(8,3),(12,2),(16,2),(24,40),(28,512)]{request[o..o+4].copy_from_slice(&v.to_le_bytes());}
        if let Ok(b)=ioctl(&dev,IOCTL_STORAGE_QUERY_PROPERTY,&request,560){
            let read=|o:usize|b.get(o..o+4).and_then(|x|x.try_into().ok()).map(u32::from_le_bytes);
            if read(0)==Some(48)&&read(4)==Some(48)&&read(8)==Some(3)&&read(12)==Some(2){
                if let(Some(off),Some(len))=(read(24),read(28)){
                    if off>=40&&len>=512{
                        let start=8usize.saturating_add(off as usize);
                        if let Some(h)=b.get(start..start.saturating_add(512)).and_then(nvme_log){result=h;result.number=number;}
                    }
                }
            }
        }
    }
    if result.temperature.is_none(){
        let mut request=[0u8;12];request[..4].copy_from_slice(&52u32.to_le_bytes());
        result.temperature=ioctl(&dev,IOCTL_STORAGE_QUERY_PROPERTY,&request,4096).ok().and_then(|b|temperature(&b));
    }
    if result.critical_warning.is_none(){
        // IOCTL_STORAGE_PREDICT_FAILURE: first DWORD is the reported prediction.
        result.predicted_failure=ioctl(&dev,0x002d1100,&[],516).ok().and_then(|b|b.get(..4).and_then(|v|v.try_into().ok()).map(|x|u32::from_le_bytes(x)!=0));
    }
    if result.temperature.is_none()&&result.critical_warning.is_none()&&result.predicted_failure.is_none(){
        result.error=Some("Health queries unsupported or access denied by this device/driver".into());
    }
    result
}

// Only accept a drive letter, never a caller-provided raw-device path.
fn open_volume(letter:&str)->io::Result<Device>{
    let drive=letter.trim_end_matches(['\\','/']);
    let bytes=drive.as_bytes();
    if bytes.len()!=2||!bytes[0].is_ascii_alphabetic()||bytes[1]!=b':'{
        return Err(io::Error::new(io::ErrorKind::InvalidInput,"Enter a drive letter like C:"));
    }
    open(&format!(r"\\.\{}",drive.to_ascii_uppercase()),GENERIC_READ)
}
pub fn journal_checkpoint(letter:&str)->io::Result<crate::journal::Checkpoint>{
    let d=open_volume(letter)?;
    crate::journal::checkpoint(&ioctl(&d,0x000900f4,&[],128)?)
}
pub fn journal_enumerate(letter:&str,cancel:&std::sync::atomic::AtomicBool)->io::Result<(u64,u64)>{
    use std::sync::atomic::Ordering;
    let d=open_volume(letter)?;
    let mut request=[0u8;24];request[16..24].copy_from_slice(&i64::MAX.to_le_bytes());
    let mut cursor=0u64;let mut count=0u64;let mut batches=0u64;
    // Enumerate names / ids only; no file-size or allocation claims.
    while !cancel.load(Ordering::Relaxed){
        request[..8].copy_from_slice(&cursor.to_le_bytes());
        let output=match ioctl(&d,0x000900b3,&request,1024*1024){
            Ok(b)=>b,Err(e) if e.raw_os_error()==Some(38)=>break,Err(e)=>return Err(e)
        };
        let(next,records)=crate::journal::parse(&output)?;
        count=count.saturating_add(records.len() as u64);batches+=1;
        if next<=cursor {return Err(io::Error::new(io::ErrorKind::InvalidData,"USN cursor did not advance"));}
        cursor=next;
    }
    if cancel.load(Ordering::Relaxed){return Err(io::Error::other("Cancelled"));}Ok((count,batches))
}
pub fn journal_changes(letter:&str,old:crate::journal::Checkpoint,cancel:&std::sync::atomic::AtomicBool)->io::Result<Vec<crate::journal::Record>>{
    use std::sync::atomic::Ordering;
    let d=open_volume(letter)?;
    let live=crate::journal::checkpoint(&ioctl(&d,0x000900f4,&[],128)?)?;
    if !old.can_resume(live){return Err(io::Error::other("Journal reset/wrapped; full scan required"));}
    let mut cursor=old.next;let mut records=Vec::new();let mut request=[0u8;40];
    request[8..12].copy_from_slice(&u32::MAX.to_le_bytes());request[32..40].copy_from_slice(&live.id.to_le_bytes());
    while cursor<live.next&&!cancel.load(Ordering::Relaxed){
        request[..8].copy_from_slice(&cursor.to_le_bytes());
        let output=ioctl(&d,0x000900bb,&request,1024*1024)?;
        let(next,batch)=crate::journal::parse(&output)?;
        let next=i64::try_from(next).map_err(|_|io::Error::other("Invalid USN"))?;
        if next<=cursor{return Err(io::Error::other("USN did not advance; full scan required"));}
        records.extend(batch.into_iter().filter(|r|r.usn<live.next));
        if records.len()>1_000_000{return Err(io::Error::other("Too many changes; full scan required"));}
        cursor=next;
    }
    if cancel.load(Ordering::Relaxed){return Err(io::Error::other("Cancelled"));}
    let after=crate::journal::checkpoint(&ioctl(&d,0x000900f4,&[],128)?)?;
    if after.id!=live.id||after.next!=live.next||after.first.max(after.lowest_valid)>old.next{return Err(io::Error::other("Journal changed during replay; full scan required"));}
    Ok(records)
}

// Direct MFT diagnostic. No arbitrary caller offset or write API is exposed.
// A page-aligned buffer and sector-aligned reads satisfy raw-volume I/O.
#[link(name="kernel32")]
extern "system" {
    fn VirtualAlloc(address:*mut c_void,size:usize,kind:u32,protect:u32)->*mut c_void;
    fn VirtualFree(address:*mut c_void,size:usize,kind:u32)->i32;
    fn SetFilePointerEx(handle:Handle,distance:i64,new:*mut i64,method:u32)->i32;
    fn ReadFile(handle:Handle,buf:*mut c_void,len:u32,read:*mut u32,overlapped:*mut c_void)->i32;
}
struct Aligned(*mut c_void,usize);
impl Aligned{
    fn new(size:usize)->io::Result<Self>{
        let p=unsafe{VirtualAlloc(ptr::null_mut(),size,0x3000,0x04)};
        if p.is_null(){Err(io::Error::last_os_error())}else{Ok(Self(p,size))}
    }
    fn read<'a>(&'a mut self,d:&Device,offset:u64,len:usize)->io::Result<&'a mut[u8]>{
        if len>self.1||offset>i64::MAX as u64||len>u32::MAX as usize{return Err(io::Error::other("Raw read range invalid"));}
        if unsafe{SetFilePointerEx(d.0,offset as i64,ptr::null_mut(),0)}==0{return Err(io::Error::last_os_error());}
        let mut n=0;let ok=unsafe{ReadFile(d.0,self.0,len as u32,&mut n,ptr::null_mut())};
        if ok==0{return Err(io::Error::last_os_error());}if n as usize!=len{return Err(io::Error::new(io::ErrorKind::UnexpectedEof,"Short raw read"));}
        Ok(unsafe{std::slice::from_raw_parts_mut(self.0.cast::<u8>(),len)})
    }
}
impl Drop for Aligned{fn drop(&mut self){unsafe{VirtualFree(self.0,0,0x8000);}}}
pub fn mft_diagnostic(letter:&str,cancel:&std::sync::atomic::AtomicBool)->io::Result<crate::mft::Summary>{
    use crate::mft::{geometry,mft_runs,Summary};use std::sync::atomic::Ordering;
    let t=Instant::now();let d=open_volume(letter)?;
    let data=ioctl(&d,0x00090064,&[],128)?;
    let g=geometry(&data)?;
    // Restrict to the NTFS 3.x versions documented in the parser.
    if data.len()<104||u16::from_le_bytes([data[100],data[101]])!=3||u16::from_le_bytes([data[102],data[103]])>1{
        return Err(io::Error::other("Unsupported or unavailable NTFS version"));
    }
    let mut buffer=Aligned::new(4*1024*1024)?;
    let first_bytes=g.record.div_ceil(g.sector)*g.sector;
    let first=buffer.read(&d,g.mft_lcn*g.cluster,first_bytes as usize)?;
    let runs=mft_runs(&mut first[..g.record as usize],g)?;
    let mut summary=Summary::default();let mut left=g.valid;let mut partial=Vec::<u8>::new();
    for run in runs{
        let mut offset=run.lcn*g.cluster;
        let mut remaining=(run.clusters*g.cluster).min(left);
        while remaining>0{
            if cancel.load(Ordering::Relaxed){return Err(io::Error::other("Cancelled"));}
            let logical=remaining.min(4*1024*1024);
            let read_size=logical.div_ceil(g.sector)*g.sector;
            let raw=buffer.read(&d,offset,read_size as usize)?;
            let slice=&mut raw[..logical as usize];summary.bytes_read+=read_size;
            let mut start=0usize;let rs=g.record as usize;
            if !partial.is_empty(){
                let n=(rs-partial.len()).min(slice.len());partial.extend_from_slice(&slice[..n]);start=n;
                if partial.len()==rs{let slot=summary.records;summary.inspect(&mut partial,slot);partial.clear();}
            }
            let complete=(slice.len()-start)/rs*rs;
            for record in slice[start..start+complete].chunks_exact_mut(rs){let slot=summary.records;summary.inspect(record,slot);}
            partial.extend_from_slice(&slice[start+complete..]);
            offset+=logical;remaining-=logical;left-=logical;
        }
        if left==0{break;}
    }
    if left!=0||!partial.is_empty(){return Err(io::Error::other("Incomplete MFT"));}
    summary.elapsed_ms=t.elapsed().as_millis();Ok(summary)
}
#[link(name="kernel32")]
extern "system" {
    fn GetVolumePathNameW(path:*const u16,volume:*mut u16,len:u32)->i32;
    fn GetVolumeNameForVolumeMountPointW(mount:*const u16,volume:*mut u16,len:u32)->i32;
}
fn volume_for_path(path:&Path)->io::Result<(String,String)>{
    let w:Vec<_>=path.as_os_str().encode_wide().chain(Some(0)).collect();
    let mut mount=vec![0u16;32768];let mut volume=vec![0u16;128];
    if unsafe{GetVolumePathNameW(w.as_ptr(),mount.as_mut_ptr(),mount.len() as u32)}==0{return Err(io::Error::last_os_error());}
    if unsafe{GetVolumeNameForVolumeMountPointW(mount.as_ptr(),volume.as_mut_ptr(),volume.len() as u32)}==0{return Err(io::Error::last_os_error());}
    Ok((from_wide(&mount),from_wide(&volume)))
}
pub fn root_seek_penalty(root:&Path)->Option<bool>{
    let(_,vol)=volume_for_path(root).ok()?;
    let v=open(vol.trim_end_matches('\\'),0).ok()?;
    let extents=parse_extents(&ioctl(&v,IOCTL_VOLUME_GET_VOLUME_DISK_EXTENTS,&[],1024).ok()?).ok()?;
    if extents.is_empty(){return None;}
    let mut unknown=false;
    for e in extents{
        let disk=open(&format!(r"\\.\PhysicalDrive{}",e.disk),0).ok();
        let mut req=[0u8;12];req[..4].copy_from_slice(&7u32.to_le_bytes());
        match disk.and_then(|d|ioctl(&d,IOCTL_STORAGE_QUERY_PROPERTY,&req,64).ok()).and_then(|b|b.get(8).copied()){
            Some(1)=>return Some(true),Some(0)=>{},_=>unknown=true,
        }
    }
    (!unknown).then_some(false)
}
pub fn root_letter(path:&Path)->Option<String>{
    use std::path::{Component,Prefix};
    let mut parts=path.components();
    let drive=match parts.next()? {Component::Prefix(p)=>match p.kind(){Prefix::Disk(d)|Prefix::VerbatimDisk(d)=>d,_=>return None},_=>return None};
    if !matches!(parts.next(),Some(Component::RootDir))||parts.next().is_some(){return None;}
    Some(format!("{}:",drive as char))
}
pub fn root_journal(root:&Path)->io::Result<(String,crate::journal::Checkpoint)>{
    let letter=root_letter(root).ok_or_else(||io::Error::other("Journal cache only supports whole drive roots"))?;
    let(_,id)=volume_for_path(root)?;
    Ok((id,journal_checkpoint(&letter)?))
}

// Read a bounded chunk of the volume bitmap at a time. ERROR_MORE_DATA can
// contain valid partial data, so it is handled separately from generic IOCTLs.
pub fn allocation_map(letter:&str,cancel:&std::sync::atomic::AtomicBool)->io::Result<crate::allocation::Map>{
    use std::sync::atomic::Ordering;
    let _quiet=ErrorMode::quiet();let d=open_volume(letter)?;let started=Instant::now();
    let mut out=vec![0u8;1024*1024];let mut cursor=0u64;let mut map=None;
    loop{
        if cancel.load(Ordering::Relaxed){return Err(io::Error::other("Cancelled"));}
        let input=cursor.to_le_bytes();let mut n=0u32;
        let ok=unsafe{DeviceIoControl(d.0,0x0009006f,input.as_ptr().cast(),8,out.as_mut_ptr().cast(),out.len() as u32,&mut n,ptr::null_mut())};
        if ok==0{let e=io::Error::last_os_error();if e.raw_os_error()!=Some(234){return Err(e);}}
        let b=out.get(..n as usize).ok_or_else(||io::Error::other("Invalid bitmap response length"))?;
        if map.is_none(){map=Some(crate::allocation::Map::from_first(b)?);}
        let m=map.as_mut().unwrap();cursor=m.add(b,cursor)?;
        if cursor==m.total{m.elapsed_ms=started.elapsed().as_millis();return Ok(map.unwrap());}
        if ok!=0||cursor%8!=0{return Err(io::Error::other("Unexpected incomplete bitmap"));}
    }
}

#[repr(C)]
struct MemoryCounters{
    cb:u32,page_fault_count:u32,peak_working_set_size:usize,working_set_size:usize,
    quota_peak_paged_pool_usage:usize,quota_paged_pool_usage:usize,
    quota_peak_non_paged_pool_usage:usize,quota_non_paged_pool_usage:usize,
    pagefile_usage:usize,peak_pagefile_usage:usize,
}
#[link(name="kernel32")]
extern "system" {fn GetCurrentProcess()->Handle;fn K32GetProcessMemoryInfo(process:Handle,counters:*mut MemoryCounters,size:u32)->i32;}
pub fn peak_working_set()->Option<u64>{
    let mut mem:MemoryCounters=unsafe{std::mem::zeroed()};mem.cb=std::mem::size_of::<MemoryCounters>()as u32;
    let size=mem.cb;let ok=unsafe{K32GetProcessMemoryInfo(GetCurrentProcess(),&mut mem,size)};
    (ok!=0).then_some(mem.peak_working_set_size as u64)
}
