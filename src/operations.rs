// Typed requests only. The elevated helper re-queries Windows storage state
// after confirmation and fails closed when identity or capability changes.
use crate::planner::{self,Target};
use serde::{Serialize,Deserialize};
use std::io;
#[derive(Debug,Clone,Serialize,Deserialize)]
#[serde(tag="kind",content="value",rename_all="snake_case")]
pub enum Operation{Resize(u64),Label(String),Letter(char),Create{size:u64,label:String},Format{label:String,confirmation:String},Delete{confirmation:String}}
fn label_valid(label:&str)->bool{
    !label.is_empty()&&label.encode_utf16().count()<=32&&!label.chars().any(|c|c.is_control()||"\\/:*?\"<>|".contains(c))
}
pub fn destructive_phrase(t:&Target,action:&str)->String{format!("{action} DISK {} PARTITION {}",t.disk_number,t.partition_number)}
#[derive(Debug,Clone,Serialize,Deserialize)]
pub struct Request{pub target:Target,pub operation:Operation}
impl Request{
    pub fn validate(&self)->io::Result<()>{
        let t=&self.target;
        if t.blocked||t.disk_id.trim().is_empty()||t.partition_id.trim().is_empty()||t.disk_id.len()>1024||t.partition_id.len()>256||t.size==0||t.offset.checked_add(t.size).is_none_or(|v|v>t.disk_size){
            return Err(io::Error::other("Invalid or protected partition identity"));
        }
        match &self.operation{
            Operation::Resize(size)=>{planner::resize(t,*size)?;},
            Operation::Label(label)=>{
                if !label_valid(label){return Err(io::Error::other("Volume label must be 1–32 UTF-16 units without invalid characters"));}
            },
            Operation::Letter(c)=>{
                if !('D'..='Z').contains(c){return Err(io::Error::other("Choose an uppercase drive letter D–Z"));}
            },
            Operation::Create{size,label}=>{
                if *size<32*1024*1024||!label_valid(label)||t.offset.checked_add(t.size).and_then(|x|x.checked_add(*size)).is_none_or(|x|x>t.disk_size){return Err(io::Error::other("Requires a valid label and at least 32 MiB unallocated space after the selected partition"));}
            },
            Operation::Format{label,confirmation}=>{
                if !label_valid(label)||*confirmation!=destructive_phrase(t,"FORMAT"){return Err(io::Error::other("Exact destructive confirmation phrase required"));}
            },
            Operation::Delete{confirmation}=>{
                if *confirmation!=destructive_phrase(t,"DELETE"){return Err(io::Error::other("Exact destructive confirmation phrase required"));}
            },
        }
        Ok(())
    }
    pub fn encode(&self)->io::Result<String>{
        self.validate()?;let data=serde_json::to_vec(self).map_err(io::Error::other)?;
        Ok(data.iter().map(|b|format!("{b:02x}")).collect())
    }
    pub fn decode(s:&str)->io::Result<Self>{
        if s.len()>16384||s.len()%2!=0||!s.bytes().all(|b|b.is_ascii_hexdigit()){return Err(io::Error::other("Invalid request encoding"));}
        let b=(0..s.len()).step_by(2).map(|n|u8::from_str_radix(&s[n..n+2],16)).collect::<Result<Vec<_>,_>>().map_err(io::Error::other)?;
        let r:Self=serde_json::from_slice(&b).map_err(io::Error::other)?;r.validate()?;Ok(r)
    }
    pub fn confirmation(&self)->String{
        let change=match &self.operation{
            Operation::Resize(n)=>format!("Resize from {} to {} ({} → {} bytes)",crate::model::gib(self.target.size),crate::model::gib(*n),self.target.size,n),
            Operation::Label(s)=>format!("Change volume label to {s:?}"),
            Operation::Letter(c)=>format!("Change drive letter to {c}: (existing shortcuts and applications may break)"),
            Operation::Create{size,label}=>format!("Create a new {} NTFS partition immediately after this partition in verified free space, label {label:?}",crate::model::gib(*size)),
            Operation::Format{label,..}=>format!("PERMANENT DATA LOSS: quick-format this entire existing partition as NTFS, label {label:?}. All existing files on the selected partition will be lost."),
            Operation::Delete{..}=>"PERMANENT DATA LOSS: remove this entire existing partition. ALL files on this selected partition will be lost.".into(),
        };
        format!("{}\nDisk {} / Partition {} · {}\nDisk ID: {}\nPartition ID: {}\nOffset: {} bytes\n\nBack up important data and close other applications before continuing. An interrupted change can cause data loss. Proceed?",change,self.target.disk_number,self.target.partition_number,self.target.model,self.target.disk_id,self.target.partition_id,self.target.offset)
    }
}
#[cfg(windows)]
pub fn apply(r:&Request,ci_fixture:Option<&std::path::Path>)->io::Result<()>{
    use std::os::windows::process::CommandExt;
    r.validate()?;
    // Request passed as JSON data, never interpolated into a PowerShell script.
    // Get-Disk UniqueId and GPT partition GUID are revalidated immediately
    // before calling the documented provider; this is not raw sector editing.
    let script=r#"$ErrorActionPreference='Stop'; $ProgressPreference='SilentlyContinue';
[Console]::OutputEncoding=[Text.UTF8Encoding]::new($false);
$r=ConvertFrom-Json $env:DISKFORGE_REQUEST; $t=$r.target;
$d=@(Get-Disk | Where-Object UniqueId -eq $t.diskId);
if($d.Count -ne 1){throw 'Ambiguous or missing disk identity'}; $d=$d[0];
if($d.Number -ne $t.diskNumber -or $d.Size -ne [uint64]$t.diskSize -or $d.IsBoot -or $d.IsSystem -or $d.IsOffline -or $d.IsReadOnly){throw 'Disk changed or is protected'};
if($env:DISKFORGE_CI_VHD){
  if($env:GITHUB_ACTIONS -ne 'true' -or -not $env:RUNNER_TEMP){throw 'CI fixture only'};
  $path=[IO.Path]::GetFullPath($env:DISKFORGE_CI_VHD);
  $root=[IO.Path]::GetFullPath($env:RUNNER_TEMP).TrimEnd('\')+'\';
  if(-not $path.StartsWith($root,[StringComparison]::OrdinalIgnoreCase) -or [IO.Path]::GetFileName($path) -notmatch '^diskforge-test-[0-9a-f-]+\.vhd$'){throw 'Invalid fixture path'};
  $image=Get-DiskImage -ImagePath $path;
  $fixture=@($image | Get-Disk);
  if(-not $image.Attached -or $fixture.Count -ne 1 -or $fixture[0].UniqueId -ne $d.UniqueId -or $d.BusType -ne 'File Backed Virtual' -or $d.Size -ne 536870912){throw 'CI fixture association not verified'};
}
$p=@(Get-Partition -DiskNumber $d.Number | Where-Object Guid -eq $t.partitionId);
if($p.Count -ne 1){throw 'Ambiguous or missing partition identity'}; $p=$p[0];
if($p.PartitionNumber -ne $t.partitionNumber -or $p.Offset -ne [uint64]$t.offset -or $p.Size -ne [uint64]$t.size -or $p.GptType -ne '{ebd0a0a2-b9e5-4433-87c0-68b6b72699c7}' -or $p.IsBoot -or $p.IsSystem -or $p.IsHidden -or $p.IsReadOnly){throw 'Partition changed or is protected'};
$v=Get-Volume -Partition $p;
if($v.FileSystem -ne 'NTFS' -or $v.HealthStatus -ne 'Healthy' -or -not $p.DriveLetter){throw 'Only healthy, letter-mounted NTFS data volumes are supported'};
$bl=Get-BitLockerVolume -MountPoint ($p.DriveLetter + ':');
if($bl.VolumeStatus -ne 'FullyDecrypted'){throw 'Encrypted or unknown BitLocker state'};
switch($r.operation.kind){
 'resize' {
    $size=[uint64]$r.operation.value; $limits=Get-PartitionSupportedSize -InputObject $p;
    if($size -lt $limits.SizeMin -or $size -gt $limits.SizeMax -or $size -eq $p.Size -or $size -gt ([uint64]$d.Size-[uint64]$p.Offset)){throw 'Resize bounds changed'};
    Resize-Partition -InputObject $p -Size $size -Confirm:$false -ErrorAction Stop;
    $q=Get-Partition -UniqueId $p.UniqueId;
    if($q.Guid -ne $p.Guid -or $q.Offset -ne $p.Offset -or $q.Size -ne $size){throw 'Resize verification failed; inspect Disk Management'};
 }
 'label' {
    $label=[string]$r.operation.value;
    if($label.Length -lt 1 -or $label.Length -gt 32 -or $label -match '[\\/:*?"<>|\x00-\x1F]'){throw 'Invalid volume label'};
    Set-Volume -InputObject $v -NewFileSystemLabel $label;
    if((Get-Volume -Partition $p).FileSystemLabel -cne $label){throw 'Label verification failed'};
 }
 'letter' {
    $letter=[string]$r.operation.value;
    if($letter -cnotmatch '^[D-Z]$' -or $letter -eq $p.DriveLetter -or (Get-PSDrive -Name $letter -ErrorAction SilentlyContinue) -or (Get-Volume -DriveLetter $letter -ErrorAction SilentlyContinue)){throw 'Drive letter is invalid or already in use'};
    Set-Partition -InputObject $p -NewDriveLetter ([char]$letter) -Confirm:$false;
    $q=Get-Partition -UniqueId $p.UniqueId;
    if($q.Guid -ne $p.Guid -or [string]$q.DriveLetter -ne $letter){throw 'Letter verification failed'};
 }
 'create' {
    $size=[uint64]$r.operation.value.size; $label=[string]$r.operation.value.label;
    if($label.Length -lt 1 -or $label.Length -gt 32 -or $label -match '[\\/:*?"<>|\x00-\x1F]' -or $size -lt 32MB -or $size % 1MB -ne 0){throw 'Invalid creation parameters'};
    $offset=[uint64]$p.Offset+[uint64]$p.Size; $remain=$offset%1MB; if($remain -ne 0){$offset+=1MB-$remain};
    if($offset -ge $d.Size -or $size -gt ([uint64]$d.Size-$offset) -or $size -gt $d.LargestFreeExtent){throw 'Insufficient contiguous free space'};
    $end=$offset+$size;
    foreach($other in Get-Partition -DiskNumber $d.Number){
       if([uint64]$other.Offset -lt $end -and ([uint64]$other.Offset+[uint64]$other.Size) -gt $offset){throw 'Creation overlaps an existing partition'};
    }
    $new=New-Partition -InputObject $d -Offset $offset -Size $size -AssignDriveLetter -ErrorAction Stop;
    if($new.DiskNumber -ne $d.Number -or $new.Offset -ne $offset -or $new.Size -ne $size -or [string]::IsNullOrWhiteSpace($new.Guid) -or $new.Guid -eq $p.Guid -or $new.IsBoot -or $new.IsSystem){throw 'New partition identity could not be verified. Inspect Disk Management; no format attempted'};
    # Format only the newly created, independently identified partition.
    $currentDisk=Get-Disk -Number $d.Number;
    if($currentDisk.UniqueId -ne $d.UniqueId -or $currentDisk.IsBoot -or $currentDisk.IsSystem){throw 'Disk identity changed. No format attempted'};
    $verify=Get-Partition -DiskNumber $d.Number -PartitionNumber $new.PartitionNumber;
    if($verify.Guid -ne $new.Guid -or $verify.Offset -ne $offset -or $verify.Size -ne $size){throw 'New partition changed. No format attempted'};
    $oldVolume=Get-Volume -Partition $verify -ErrorAction SilentlyContinue;
    if($oldVolume -and $oldVolume.FileSystem -and $oldVolume.FileSystem -ne 'RAW' -and $oldVolume.FileSystem -ne 'Unknown'){throw 'Unexpected existing filesystem; not formatting'};
    Format-Volume -Partition $verify -FileSystem NTFS -NewFileSystemLabel $label -Confirm:$false -ErrorAction Stop | Out-Null;
    $actual=Get-Volume -Partition $verify;
    if($actual.FileSystem -ne 'NTFS' -or $actual.FileSystemLabel -cne $label){throw 'Created partition verification failed'};
 }
 'format' {
    $label=[string]$r.operation.value.label;
    if($r.operation.value.confirmation -cne ("FORMAT DISK "+$d.Number+" PARTITION "+$p.PartitionNumber) -or $label.Length -lt 1 -or $label.Length -gt 32 -or $label -match '[\\/:*?"<>|\x00-\x1F]'){throw 'Invalid format confirmation'};
    Format-Volume -Partition $p -FileSystem NTFS -NewFileSystemLabel $label -Confirm:$false -ErrorAction Stop | Out-Null;
    $q=Get-Partition -DiskNumber $d.Number -PartitionNumber $p.PartitionNumber;
    $actual=Get-Volume -Partition $q;
    if($q.Guid -ne $p.Guid -or $q.Offset -ne $p.Offset -or $q.Size -ne $p.Size -or $actual.FileSystemLabel -cne $label -or $actual.FileSystem -ne 'NTFS'){throw 'Format verification failed; inspect Disk Management'};
 }
 'delete' {
    if($r.operation.value.confirmation -cne ("DELETE DISK "+$d.Number+" PARTITION "+$p.PartitionNumber)){throw 'Invalid delete confirmation'};
    Remove-Partition -InputObject $p -Confirm:$false -ErrorAction Stop;
    if(@(Get-Partition -DiskNumber $d.Number | Where-Object Guid -eq $p.Guid).Count -ne 0){throw 'Delete verification failed; inspect Disk Management'};
 }
 default {throw 'Unsupported operation'}
}
"#;
    let json=serde_json::to_string(r).map_err(io::Error::other)?;
    let root=std::env::var_os("SystemRoot").ok_or_else(||io::Error::other("Windows system directory unavailable"))?;
    let exe=std::path::PathBuf::from(root).join("System32").join("WindowsPowerShell").join("v1.0").join("powershell.exe");
    let mut cmd=std::process::Command::new(exe);
    // Remove inherited fixture override except for explicit CI-only mode.
    cmd.env_remove("DISKFORGE_CI_VHD").env("DISKFORGE_REQUEST",json);
    if let Some(path)=ci_fixture{cmd.env("DISKFORGE_CI_VHD",path);}
    let out=cmd.args(["-NoLogo","-NoProfile","-NonInteractive","-Command",script]).creation_flags(0x08000000).output()?;
    if !out.status.success(){return Err(io::Error::other(String::from_utf8_lossy(&out.stderr).trim().to_owned()));}
    Ok(())
}
#[cfg(test)]
mod tests{
    use super::*;
    #[test]fn request_roundtrip_and_validation(){
        let t=Target{disk_id:"A".into(),partition_id:"B".into(),offset:100,size:200,disk_size:500,minimum:Some(100),maximum:Some(400),..Default::default()};
        let r=Request{target:t.clone(),operation:Operation::Resize(300)};
        assert!(Request::decode(&r.encode().unwrap()).is_ok());assert!(Request::decode("zz").is_err());
        assert!(Request{target:t.clone(),operation:Operation::Letter('C')}.validate().is_err());
        assert!(Request{target:t.clone(),operation:Operation::Label("a/b".into())}.validate().is_err());
        assert!(Request{target:t.clone(),operation:Operation::Delete{confirmation:"DELETE".into()}}.validate().is_err());
        assert!(Request{target:t.clone(),operation:Operation::Delete{confirmation:destructive_phrase(&t,"DELETE")}}.validate().is_ok());
        assert!(Request{target:t,operation:Operation::Create{size:32*1024*1024,label:"valid".into()}}.validate().is_err());
    }
}

// Launch and wait for the separate, minimal elevated binary. There is no
// privileged background service; UAC and a second default-No confirmation
// occur per request.
#[cfg(windows)]
pub fn launch(r:&Request)->io::Result<()>{
    use std::{ffi::c_void,os::windows::ffi::OsStrExt,ptr};
    type Handle=*mut c_void;
    #[repr(C)]
    struct ExecInfo{
        size:u32,mask:u32,hwnd:Handle,verb:*const u16,file:*const u16,parameters:*const u16,directory:*const u16,
        show:i32,instance:Handle,id_list:*mut c_void,class:*const u16,key:Handle,hotkey:u32,icon:Handle,process:Handle,
    }
    #[link(name="shell32")]extern "system"{fn ShellExecuteExW(info:*mut ExecInfo)->i32;}
    #[link(name="kernel32")]extern "system"{
        fn WaitForSingleObject(handle:Handle,ms:u32)->u32;
        fn GetExitCodeProcess(process:Handle,exit:*mut u32)->i32;
        fn CloseHandle(handle:Handle)->i32;
    }
    #[link(name="ole32")]extern "system"{fn CoInitializeEx(reserved:*mut c_void,mode:u32)->i32;fn CoUninitialize();}
    struct Com;
    impl Drop for Com{fn drop(&mut self){unsafe{CoUninitialize();}}}
    let hr=unsafe{CoInitializeEx(ptr::null_mut(),2|4)};
    if hr<0{return Err(io::Error::other(format!("COM initialization failed: {hr:#x}")));}let _com=Com;
    let current=std::env::current_exe()?;
    let exe=current.parent().ok_or_else(||io::Error::other("Missing executable directory"))?.join("df-admin.exe");
    if !exe.is_file(){return Err(io::Error::other("Elevated helper unavailable; install the latest DiskForge release"));}
    let exe:Vec<u16>=exe.as_os_str().encode_wide().chain(Some(0)).collect();
    let verb:Vec<u16>="runas".encode_utf16().chain(Some(0)).collect();
    let params:Vec<u16>=format!("--request {}",r.encode()?).encode_utf16().chain(Some(0)).collect();
    let mut info:ExecInfo=unsafe{std::mem::zeroed()};
    info.size=std::mem::size_of::<ExecInfo>()as u32;info.mask=0x40|0x100;info.verb=verb.as_ptr();info.file=exe.as_ptr();info.parameters=params.as_ptr();info.show=1;
    if unsafe{ShellExecuteExW(&mut info)}==0{return Err(io::Error::last_os_error());}
    if info.process.is_null(){return Err(io::Error::other("Elevated operation status unavailable; inspect Disk Management before retrying"));}
    let wait=unsafe{WaitForSingleObject(info.process,u32::MAX)};let mut code=1u32;
    let ok=unsafe{GetExitCodeProcess(info.process,&mut code)};unsafe{CloseHandle(info.process);}
    if wait!=0||ok==0||code!=0{return Err(io::Error::other("Operation cancelled or not verified. Refresh and inspect Disk Management before retrying."));}
    Ok(())
}
#[cfg(not(windows))]
pub fn launch(_: &Request)->io::Result<()>{Err(io::Error::other("Windows required"))}
