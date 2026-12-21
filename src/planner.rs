use serde::{Deserialize,Serialize};
use std::io;
#[derive(Debug,Clone,Default,Deserialize,Serialize)]
#[serde(rename_all="camelCase")]
pub struct Target{
    pub disk_number:u32,pub partition_number:u32,pub model:String,pub disk_id:String,pub partition_id:String,
    pub offset:u64,pub size:u64,pub disk_size:u64,pub minimum:Option<u64>,pub maximum:Option<u64>,
    pub blocked:bool,pub reason:String,
}
#[derive(Debug,Clone,Copy,PartialEq,Eq)]
pub enum Direction{Shrink,Extend}
#[derive(Debug,Clone)]
pub struct Plan{pub direction:Direction,pub size:u64,pub delta:u64}
pub fn resize(t:&Target,size:u64)->io::Result<Plan>{
    let invalid=|s|io::Error::new(io::ErrorKind::InvalidInput,s);
    if t.blocked||t.disk_id.trim().is_empty()||t.partition_id.trim().is_empty(){return Err(invalid("Protected or unidentified target"));}
    let(Some(min),Some(max))=(t.minimum,t.maximum)else{return Err(invalid("Windows did not provide resize limits"));};
    if min==0||min>t.size||max<t.size||size<min||size>max||t.offset.checked_add(size).is_none_or(|n|n>t.disk_size){return Err(invalid("Outside the current supported resize range"));}
    if size==t.size{return Err(invalid("The requested size is unchanged"));}
    let(direction,delta)=if size<t.size{(Direction::Shrink,t.size-size)}else{(Direction::Extend,size-t.size)};
    Ok(Plan{direction,size,delta})
}
#[cfg(windows)]
pub fn query(disk:u32,partition:u32)->io::Result<Target>{
    use std::os::windows::process::CommandExt;
    // Interpolate only typed integers. No caller-controlled script/command/path.
    let script=format!(r#"$ErrorActionPreference='Stop'; $ProgressPreference='SilentlyContinue';
[Console]::OutputEncoding=[Text.UTF8Encoding]::new($false);
$d=Get-Disk -Number {disk}; $p=Get-Partition -DiskNumber {disk} -PartitionNumber {partition};
$basic=($p.GptType -eq '{{ebd0a0a2-b9e5-4433-87c0-68b6b72699c7}}');
$protected=([bool]($d.IsBoot -or $d.IsSystem -or $d.IsOffline -or $d.IsReadOnly -or $p.IsBoot -or $p.IsSystem -or $p.IsHidden -or $p.IsReadOnly -or -not $basic));
$reason=if($protected){{'Protected, offline, read-only or non-basic GPT data partition'}}else{{''}};
$min=$null; $max=$null;
if(-not $protected){{
  try {{
    $v=Get-Volume -Partition $p;
    if($v.FileSystem -ne 'NTFS' -or $v.HealthStatus -ne 'Healthy'){{throw 'Only healthy NTFS data volumes are planned'}}
    # Standard-user preview may be unable to read encryption state.
    # The independently elevated operation always requires verified FullyDecrypted.
    $bl=$null;
    try {{ $bl=Get-BitLockerVolume -MountPoint ($v.DriveLetter + ':'); }} catch {{ $reason='BitLocker status unavailable until elevated verification'; }}
    if($bl -and $bl.VolumeStatus -ne 'FullyDecrypted'){{throw 'Encrypted or unknown BitLocker state'}}
    if(-not $bl){{$reason='BitLocker status unavailable until elevated verification'}}
    $limits=Get-PartitionSupportedSize -DiskNumber {disk} -PartitionNumber {partition};
    $min=[uint64]$limits.SizeMin; $max=[uint64]$limits.SizeMax;
  }} catch {{ $protected=$true; $reason=$_.Exception.Message; }}
}}
[pscustomobject]@{{diskNumber=[uint32]$d.Number;partitionNumber=[uint32]$p.PartitionNumber;model=[string]$d.FriendlyName;diskId=[string]$d.UniqueId;partitionId=[string]$p.Guid;offset=[uint64]$p.Offset;size=[uint64]$p.Size;diskSize=[uint64]$d.Size;minimum=$min;maximum=$max;blocked=[bool]$protected;reason=[string]$reason}} | ConvertTo-Json -Compress"#);
    let root=std::env::var_os("SystemRoot").ok_or_else(||io::Error::other("Windows system directory unavailable"))?;
    let exe=std::path::PathBuf::from(root).join("System32").join("WindowsPowerShell").join("v1.0").join("powershell.exe");
    let output=std::process::Command::new(exe).args(["-NoLogo","-NoProfile","-NonInteractive","-Command",&script]).creation_flags(0x08000000).output()?;
    if !output.status.success(){return Err(io::Error::other(String::from_utf8_lossy(&output.stderr).trim().to_owned()));}
    let t:Target=serde_json::from_slice(&output.stdout).map_err(io::Error::other)?;
    if t.disk_number!=disk||t.partition_number!=partition{return Err(io::Error::other("Partition identity mismatch"));}
    Ok(t)
}
#[cfg(not(windows))]
pub fn query(_:u32,_:u32)->io::Result<Target>{Err(io::Error::other("Windows required"))}
#[cfg(test)]
mod tests{
    use super::*;
    #[test]fn protected_and_bounds(){let mut t=Target{disk_id:"disk".into(),partition_id:"part".into(),offset:100,size:200,disk_size:500,minimum:Some(100),maximum:Some(400),..Default::default()};assert_eq!(resize(&t,150).unwrap().delta,50);assert_eq!(resize(&t,300).unwrap().direction,Direction::Extend);assert!(resize(&t,401).is_err());t.blocked=true;assert!(resize(&t,150).is_err());}
}
