// Adapted from Summe-rsnow/Baozi ee948fca035f8a81d171f8a621577cf3b918179e
// src/accelerator/doh.rs, Apache-2.0 (see Baozi-LICENSE).
// Extracted wire codec only, adjusted for Rust 2021.
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};
const MIN_TTL_SECS: u64 = 30;
const MAX_TTL_SECS: u64 = 600;
pub(crate) fn encode_dns_query_a(host: &str) -> Result<Vec<u8>, String> {
    let trimmed = host.trim().trim_end_matches('.');
    if trimmed.is_empty() {
        return Err("Cannot encode DNS query for empty hostname".to_string());
    }

    let mut out = Vec::with_capacity(trimmed.len() + 20);
    // Transaction ID (0x1234), Flags (0x0100 = standard query, RD=1), QDCOUNT=1, AN/NS/AR=0
    out.extend_from_slice(&[
        0x12, 0x34, 0x01, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
    ]);

    for label in trimmed.split('.') {
        let bytes = label.as_bytes();
        if bytes.is_empty() || bytes.len() > 63 {
            return Err(format!("Invalid DNS label `{label}` in `{host}`"));
        }
        out.push(bytes.len() as u8);
        out.extend_from_slice(bytes);
    }
    out.push(0x00); // root label
    out.extend_from_slice(&[0x00, 0x01]); // QTYPE = A (1)
    out.extend_from_slice(&[0x00, 0x01]); // QCLASS = IN (1)
    Ok(out)
}

/// Parses an RFC 1035 DNS wireformat response and extracts non-loopback A/AAAA records.
pub(crate) fn parse_dns_wire_response(bytes: &[u8]) -> Result<(Vec<IpAddr>, u64), String> {
    if bytes.len() < 12 {
        return Err("DNS wire response truncated (< 12 bytes)".to_string());
    }
    let flags = u16::from_be_bytes([bytes[2], bytes[3]]);
    let qr = (flags & 0x8000) != 0;
    let rcode = flags & 0x000F;
    if !qr {
        return Err("DNS wire payload is not a response".to_string());
    }
    if rcode != 0 {
        return Err(format!("DNS wire response returned RCODE {rcode}"));
    }

    let qdcount = u16::from_be_bytes([bytes[4], bytes[5]]) as usize;
    let ancount = u16::from_be_bytes([bytes[6], bytes[7]]) as usize;

    let mut offset = 12usize;
    for _ in 0..qdcount {
        offset = skip_dns_name(bytes, offset)?;
        if offset + 4 > bytes.len() {
            return Err("DNS wire question truncated".to_string());
        }
        offset += 4; // QTYPE + QCLASS
    }

    let mut ips = Vec::new();
    let mut min_ttl = MAX_TTL_SECS;

    for _ in 0..ancount {
        if offset >= bytes.len() {
            break;
        }
        offset = skip_dns_name(bytes, offset)?;
        if offset + 10 > bytes.len() {
            return Err("DNS wire answer header truncated".to_string());
        }
        let rtype = u16::from_be_bytes([bytes[offset], bytes[offset + 1]]);
        let ttl = u32::from_be_bytes([
            bytes[offset + 4],
            bytes[offset + 5],
            bytes[offset + 6],
            bytes[offset + 7],
        ]) as u64;
        let rdlength = u16::from_be_bytes([bytes[offset + 8], bytes[offset + 9]]) as usize;
        offset += 10;
        if offset + rdlength > bytes.len() {
            return Err("DNS wire answer RDATA truncated".to_string());
        }
        let rdata = &bytes[offset..offset + rdlength];
        offset += rdlength;

        let parsed_ip = match (rtype, rdlength) {
            (1, 4) => Some(IpAddr::V4(Ipv4Addr::new(
                rdata[0], rdata[1], rdata[2], rdata[3],
            ))),
            (28, 16) => {
                let arr: [u8; 16] = rdata.try_into().expect("16-byte AAAA slice");
                Some(IpAddr::V6(Ipv6Addr::from(arr)))
            }
            _ => None,
        };

        if let Some(ip) = parsed_ip.filter(|i| !i.is_loopback()) {
            ips.push(ip);
            if ttl > 0 {
                min_ttl = min_ttl.min(ttl);
            }
        }
    }

    ips.sort_by_key(|ip| if ip.is_ipv4() { 0 } else { 1 });

    if ips.is_empty() {
        return Err("DNS wire response contained no usable A/AAAA records".to_string());
    }

    Ok((ips, min_ttl.clamp(MIN_TTL_SECS, MAX_TTL_SECS)))
}

fn skip_dns_name(bytes: &[u8], mut offset: usize) -> Result<usize, String> {
    let mut jumped_steps = 0usize;
    while offset < bytes.len() {
        let len = bytes[offset];
        if len == 0 {
            return Ok(offset + 1);
        }
        if (len & 0xC0) == 0xC0 {
            if offset + 2 > bytes.len() {
                return Err("DNS wire name compression pointer truncated".to_string());
            }
            return Ok(offset + 2);
        }
        let label_len = len as usize;
        offset += 1 + label_len;
        jumped_steps += 1;
        if jumped_steps > 128 || offset > bytes.len() {
            return Err("Malformed DNS wire name".to_string());
        }
    }
    Err("Unterminated DNS wire name".to_string())
}
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn encodes_and_parses_rfc8484_dns_wire_response() {
        let query = encode_dns_query_a("store.steampowered.com").expect("encode query");
        assert!(query.len() > 20);
        // Header flags RD=1, QDCOUNT=1
        assert_eq!(query[2], 0x01);
        assert_eq!(query[5], 0x01);

        // Craft a DNS response mirroring the query + 2 answers (loopback filtered + real A record)
        let mut resp = query.clone();
        resp[2] = 0x81; // QR=1, RD=1
        resp[3] = 0x80; // RA=1, RCODE=0
        resp[6] = 0x00;
        resp[7] = 0x02; // ANCOUNT = 2

        // Answer 1: compressed pointer 0xC00C, TYPE=A, CLASS=IN, TTL=60, RDATA=127.0.0.1 (should be ignored)
        resp.extend_from_slice(&[
            0xC0, 0x0C, 0x00, 0x01, 0x00, 0x01, 0x00, 0x00, 0x00, 0x3C, 0x00, 0x04, 127, 0, 0, 1,
        ]);
        // Answer 2: compressed pointer 0xC00C, TYPE=A, CLASS=IN, TTL=90, RDATA=23.1.17.37
        resp.extend_from_slice(&[
            0xC0, 0x0C, 0x00, 0x01, 0x00, 0x01, 0x00, 0x00, 0x00, 0x5A, 0x00, 0x04, 23, 1, 17, 37,
        ]);

        let (ips, ttl) = parse_dns_wire_response(&resp).expect("parse wire response");
        assert_eq!(ips, vec!["23.1.17.37".parse::<IpAddr>().unwrap()]);
        assert_eq!(ttl, 90);
    }
}
