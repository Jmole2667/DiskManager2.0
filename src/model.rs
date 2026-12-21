#[derive(Debug, Clone, Default)]
pub struct Partition {
    pub number: u32,
    pub start: u64,
    pub length: u64,
    pub style: String,
    pub name: String,
}
#[derive(Debug, Clone, Default)]
pub struct Disk {
    pub number: u32,
    pub model: String,
    pub length: u64,
    pub partitions: Vec<Partition>,
    pub layout_known: bool,
    pub error: Option<String>,
}
#[derive(Debug, Clone, Default)]
pub struct Extent {
    pub disk: u32,
    pub start: u64,
    pub length: u64,
}
#[derive(Debug, Clone, Default)]
pub struct Volume {
    pub id: String,
    pub mounts: Vec<String>,
    pub label: String,
    pub filesystem: String,
    pub total: Option<u64>,
    pub free: Option<u64>,
    pub extents: Vec<Extent>,
}
#[derive(Debug, Clone, Default)]
pub struct Snapshot {
    pub disks: Vec<Disk>,
    pub volumes: Vec<Volume>,
    pub elapsed_ms: u128,
    pub warnings: Vec<String>,
}

fn u32_at(b: &[u8], off: usize) -> Option<u32> {
    Some(u32::from_le_bytes(b.get(off..off.checked_add(4)?)?.try_into().ok()?))
}
fn u64_at(b: &[u8], off: usize) -> Option<u64> {
    Some(u64::from_le_bytes(b.get(off..off.checked_add(8)?)?.try_into().ok()?))
}
fn wide_string(b: &[u8]) -> String {
    let v: Vec<_> = b.chunks_exact(2).map(|a| u16::from_le_bytes([a[0],a[1]]))
        .take_while(|c| *c != 0).collect();
    String::from_utf16_lossy(&v)
}
// Windows x64/ARM64 DRIVE_LAYOUT_INFORMATION_EX ABI: 48-byte header,
// 144-byte PARTITION_INFORMATION_EX entries. Reject inconsistent/truncated buffers.
pub fn parse_layout(b: &[u8]) -> Result<Vec<Partition>, &'static str> {
    let count = u32_at(b, 4).ok_or("missing partition count")? as usize;
    const HEAD: usize = 48;
    const STRIDE: usize = 144;
    let expected = count.checked_mul(STRIDE).and_then(|x| x.checked_add(HEAD)).ok_or("layout size overflow")?;
    if b.len() < expected { return Err("truncated partition layout"); }
    let mut partitions = Vec::with_capacity(count);
    for i in 0..count {
        let p = &b[HEAD+i*STRIDE..HEAD+(i+1)*STRIDE];
        let style = u32_at(p, 0).unwrap();
        let start = u64_at(p, 8).unwrap();
        let length = u64_at(p, 16).unwrap();
        let number = u32_at(p, 24).unwrap();
        if length == 0 || number == 0 { continue; }
        if start > i64::MAX as u64 || length > i64::MAX as u64 || start.checked_add(length).is_none() {
            return Err("invalid partition range");
        }
        let (style, name) = match style {
            0 => ("MBR".into(), format!("Type 0x{:02X}", p[32])),
            1 => ("GPT".into(), wide_string(&p[72..144])),
            2 => ("RAW".into(), String::new()),
            _ => ("Unknown".into(), String::new()),
        };
        partitions.push(Partition { number, start, length, style, name });
    }
    partitions.sort_unstable_by_key(|p| p.start);
    Ok(partitions)
}
// Windows x64/ARM64 VOLUME_DISK_EXTENTS: aligned 8-byte header and 24-byte extent.
pub fn parse_extents(b: &[u8]) -> Result<Vec<Extent>, &'static str> {
    let n = u32_at(b,0).ok_or("missing extent count")? as usize;
    let required = n.checked_mul(24).and_then(|x|x.checked_add(8)).ok_or("extent overflow")?;
    if b.len() < required { return Err("truncated extents"); }
    let mut out = Vec::with_capacity(n);
    for i in 0..n {
        let p=&b[8+i*24..8+(i+1)*24];
        out.push(Extent { disk:u32_at(p,0).unwrap(), start:u64_at(p,8).unwrap(), length:u64_at(p,16).unwrap() });
    }
    Ok(out)
}
pub fn parse_length(b:&[u8])->Option<u64> { u64_at(b,0) }
pub fn parse_model(b:&[u8])->Option<String> {
    let sz=u32_at(b,4)? as usize;
    let b=b.get(..sz.min(b.len()))?;
    let field=|off|->String{
        let Some(pos)=u32_at(b,off).map(|x|x as usize) else { return String::new(); };
        if pos==0 {return String::new();}
        b.get(pos..).map(|s|String::from_utf8_lossy(&s[..s.iter().position(|c|*c==0).unwrap_or(s.len())]).trim().to_owned()).unwrap_or_default()
    };
    let name=format!("{} {}",field(12),field(16)).trim().to_owned();
    (!name.is_empty()).then_some(name)
}
pub fn gib(n:u64)->String {
    let bytes = n as f64;
    for (unit,scale) in [("TiB",1099511627776.0),("GiB",1073741824.0),("MiB",1048576.0),("KiB",1024.0)] {
        if bytes>=scale { return format!("{:.1} {}",bytes/scale,unit); }
    }
    format!("{} B",n)
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test] fn truncated_layout_rejected(){assert!(parse_layout(&[0;47]).is_err());}
    #[test] fn layout_fixture(){
        let mut b=vec![0;192];b[4..8].copy_from_slice(&1u32.to_le_bytes());
        b[48..52].copy_from_slice(&1u32.to_le_bytes());
        b[56..64].copy_from_slice(&1048576u64.to_le_bytes());
        b[64..72].copy_from_slice(&2097152u64.to_le_bytes());
        b[72..76].copy_from_slice(&1u32.to_le_bytes());
        b[120..122].copy_from_slice(&65u16.to_le_bytes());
        let p=parse_layout(&b).unwrap();assert_eq!(p[0].name,"A");assert_eq!(p[0].length,2097152);
    }
    #[test] fn extent_fixture(){
        let mut b=vec![0;32];b[..4].copy_from_slice(&1u32.to_le_bytes());
        b[8..12].copy_from_slice(&3u32.to_le_bytes());b[16..24].copy_from_slice(&1024u64.to_le_bytes());
        assert_eq!(parse_extents(&b).unwrap()[0].disk,3);assert!(parse_extents(&b[..31]).is_err());
    }
}
