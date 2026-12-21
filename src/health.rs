// Decode only documented query responses, never set drive features.
#[derive(Debug,Clone,Default)]
pub struct Health{
    pub number:u32,pub temperature:Option<i16>,pub percent_used:Option<u8>,
    pub spare:Option<u8>,pub power_hours:Option<u128>,pub media_errors:Option<u128>,
    pub critical_warning:Option<u8>,pub predicted_failure:Option<bool>,pub error:Option<String>,
}
pub fn nvme_log(b:&[u8])->Option<Health>{
    if b.len()<512{return None;}
    let kelvin=u16::from_le_bytes(b[1..3].try_into().ok()?);
    let count=|o:usize|u128::from_le_bytes(b[o..o+16].try_into().unwrap());
    Some(Health{
        temperature:(kelvin>0&&kelvin<1000).then_some(kelvin as i16-273),
        percent_used:Some(b[5]),spare:(b[3]<=100).then_some(b[3]),power_hours:Some(count(128)),
        media_errors:Some(count(160)),critical_warning:Some(b[0]),..Default::default()
    })
}
pub fn temperature(b:&[u8])->Option<i16>{
    let size=u32::from_le_bytes(b.get(4..8)?.try_into().ok()?)as usize;
    let count=u16::from_le_bytes(b.get(12..14)?.try_into().ok()?)as usize;
    let bytes=b.get(..size)?;
    if count==0||bytes.len()<24+16*count{return None;}
    let first=bytes.get(24..40)?;let value=i16::from_le_bytes(first[2..4].try_into().ok()?);
    (value!=i16::MIN).then_some(value)
}
#[cfg(test)]
mod tests{
    use super::*;
    #[test]fn smart_log(){let mut b=[0u8;512];b[1..3].copy_from_slice(&312u16.to_le_bytes());b[3]=98;b[5]=2;b[128..144].copy_from_slice(&1234u128.to_le_bytes());assert_eq!(nvme_log(&b).unwrap().temperature,Some(39));assert_eq!(nvme_log(&b).unwrap().power_hours,Some(1234));assert!(nvme_log(&b[..100]).is_none());}
    #[test]fn thermal(){let mut b=[0u8;40];b[4..8].copy_from_slice(&40u32.to_le_bytes());b[12..14].copy_from_slice(&1u16.to_le_bytes());b[26..28].copy_from_slice(&37i16.to_le_bytes());assert_eq!(temperature(&b),Some(37));assert!(temperature(&b[..39]).is_none());}
}
