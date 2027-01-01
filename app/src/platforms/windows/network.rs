use super::{connect, rows, trimmed, Unread};
use crate::facts::*;
use serde::Deserialize;
use std::net::IpAddr;

const ADAPTER: &str = "WMI MSFT_NetAdapter";
const CONFIG: &str = "WMI Win32_NetworkAdapterConfiguration";

#[derive(Deserialize)]
#[allow(non_snake_case)]
struct AdapterRow {
    InterfaceIndex: Option<u32>,
    InterfaceDescription: Option<String>,
    MediaConnectState: Option<u32>,
    ReceiveLinkSpeed: Option<u64>,
    PermanentAddress: Option<String>,
}

#[derive(Deserialize)]
#[allow(non_snake_case)]
struct ConfigRow {
    InterfaceIndex: Option<u32>,
    MACAddress: Option<String>,
    IPAddress: Option<Vec<String>>,
}

pub fn read() -> NetworkFacts {
    let adapters = connect("ROOT\\StandardCimv2").and_then(|wmi| {
        rows(
            &wmi,
            "SELECT InterfaceIndex, InterfaceDescription, MediaConnectState, \
             ReceiveLinkSpeed, PermanentAddress FROM MSFT_NetAdapter \
             WHERE HardwareInterface = TRUE",
        )
    });
    let configs = connect("ROOT\\CIMV2").and_then(|wmi| {
        rows(
            &wmi,
            "SELECT InterfaceIndex, MACAddress, IPAddress \
             FROM Win32_NetworkAdapterConfiguration",
        )
    });
    match adapters {
        Ok(adapters) => to_facts(adapters, configs),
        Err(e) => NetworkFacts {
            adapters: e.reading(ADAPTER),
        },
    }
}

fn to_facts(mut found: Vec<AdapterRow>, configs: Result<Vec<ConfigRow>, Unread>) -> NetworkFacts {
    found.sort_by_key(|a| a.InterfaceIndex);
    let adapters = found
        .into_iter()
        .map(|a| {
            let connected = match a.MediaConnectState {
                Some(1) => Some(true),
                Some(2) => Some(false),
                _ => None,
            };
            let config = configs.as_ref().ok().and_then(|rows| {
                rows.iter()
                    .find(|c| c.InterfaceIndex.is_some() && c.InterfaceIndex == a.InterfaceIndex)
            });
            let mac = config.and_then(|c| trimmed(c.MACAddress.clone()));
            let addresses: Vec<IpAddr> = config
                .and_then(|c| c.IPAddress.as_ref())
                .into_iter()
                .flatten()
                .filter_map(|ip| ip.parse().ok())
                .collect();
            NetAdapter {
                name: Reading::from_option(trimmed(a.InterfaceDescription), ADAPTER),
                connected: Reading::from_option(connected, ADAPTER),
                // Windows keeps a meaningless speed for a link that is down.
                link_bps: Reading::from_option(
                    a.ReceiveLinkSpeed
                        .filter(|v| connected != Some(false) && *v > 0 && *v < u64::MAX / 2),
                    ADAPTER,
                ),
                mac: match mac {
                    Some(mac) => Reading::found(mac, CONFIG),
                    None => Reading::from_option(
                        a.PermanentAddress.as_deref().and_then(mac_text),
                        ADAPTER,
                    ),
                },
                addresses: match &configs {
                    Ok(_) => {
                        Reading::from_option(Some(addresses).filter(|a| !a.is_empty()), CONFIG)
                    }
                    Err(e) => e.reading(CONFIG),
                },
            }
        })
        .collect();
    NetworkFacts {
        adapters: Reading::found(adapters, ADAPTER),
    }
}

/// `02005E100001` as `02:00:5E:10:00:01`.
fn mac_text(raw: &str) -> Option<String> {
    let digits: Vec<char> = raw.chars().filter(char::is_ascii_hexdigit).collect();
    let pairs: Vec<String> = digits.chunks(2).map(|c| c.iter().collect()).collect();
    (digits.len() == 12).then(|| pairs.join(":"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn adapter(index: u32, state: u32) -> AdapterRow {
        AdapterRow {
            InterfaceIndex: Some(index),
            InterfaceDescription: Some("Example Ethernet".into()),
            MediaConnectState: Some(state),
            ReceiveLinkSpeed: Some(2_500_000_000),
            PermanentAddress: Some("02005E100001".into()),
        }
    }

    fn only(rows: Vec<AdapterRow>, configs: Result<Vec<ConfigRow>, Unread>) -> NetAdapter {
        to_facts(rows, configs).adapters.value().unwrap()[0].clone()
    }

    #[test]
    fn connected_adapter_has_speed_and_addresses() {
        let a = only(
            vec![adapter(4, 1)],
            Ok(vec![ConfigRow {
                InterfaceIndex: Some(4),
                MACAddress: Some("02:00:5E:10:00:02".into()),
                IPAddress: Some(vec!["192.0.2.7".into(), "fe80::1".into()]),
            }]),
        );
        assert_eq!(a.link_bps.value(), Some(&2_500_000_000));
        assert_eq!(a.mac.value().unwrap(), "02:00:5E:10:00:02");
        assert_eq!(a.addresses.value().unwrap().len(), 2);
    }

    #[test]
    fn disconnected_adapter_has_no_speed() {
        let a = only(vec![adapter(4, 2)], Ok(vec![]));
        assert_eq!(a.connected.value(), Some(&false));
        assert_eq!(a.link_bps.reason(), Some(MissingReason::NotPresent));
        assert_eq!(a.mac.value().unwrap(), "02:00:5E:10:00:01");
        assert_eq!(a.addresses.reason(), Some(MissingReason::NotPresent));
    }

    #[test]
    fn unknown_connection_is_not_a_no() {
        let a = only(vec![adapter(4, 0)], Err(Unread::denied()));
        assert!(a.connected.value().is_none());
        assert_eq!(a.addresses.reason(), Some(MissingReason::AccessDenied));
    }
}
