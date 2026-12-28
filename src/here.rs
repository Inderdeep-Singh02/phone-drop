//! Which networks this laptop is on.
//!
//! Windows recognises a network by its name together with its router, so another Wi-Fi with the same
//! name does not count as the same network. Uses COM: call it from the one Windows thread.

use std::cell::RefCell;
use std::collections::HashMap;
use std::net::Ipv4Addr;

use windows::Win32::NetworkManagement::IpHelper::{
    GAA_FLAG_INCLUDE_GATEWAYS, GAA_FLAG_SKIP_ANYCAST, GAA_FLAG_SKIP_DNS_SERVER, GAA_FLAG_SKIP_MULTICAST, GetAdaptersAddresses,
    GetIfEntry2, IP_ADAPTER_ADDRESSES_LH, MIB_IF_ROW2,
};
use windows::Win32::NetworkManagement::Ndis::IfOperStatusUp;
use windows::Win32::Networking::NetworkListManager::{
    INetworkListManager, NLM_NETWORK_CATEGORY_DOMAIN_AUTHENTICATED, NLM_NETWORK_CATEGORY_PRIVATE, NetworkListManager,
};
use windows::Win32::Networking::WinSock::{AF_INET, SOCKADDR_IN};
use windows::Win32::System::Com::{CLSCTX_ALL, CoCreateInstance};
use windows::core::GUID;

use crate::firewall::{COMPANY, HOME, PUBLIC};
use crate::networks::Network;

thread_local! {
    static MANAGER: RefCell<Option<INetworkListManager>> = const { RefCell::new(None) };
}

fn written(id: GUID) -> String {
    format!("{{{id:?}}}")
}

#[derive(Debug)]
struct Adapter {
    addresses: Vec<Ipv4Addr>,
    vpn: bool,
    /// Phones join this laptop here: "Mobile hotspot" in Windows' settings.
    own_hotspot: bool,
}

const WIFI: u32 = 71;
/// Dial-up and most company VPNs, those that WireGuard and the like make, and tunnels.
const VPN: [u32; 3] = [23, 53, 131];

/// Windows makes an adapter for its hotspot that isn't really there, and is its router: it ends in .1 and
/// there is nowhere to go from it.
unsafe fn is_own_hotspot(adapter: &IP_ADAPTER_ADDRESSES_LH, addresses: &[Ipv4Addr]) -> bool {
    let likely = adapter.IfType == WIFI && adapter.OperStatus == IfOperStatusUp && adapter.FirstGatewayAddress.is_null();
    if !likely || !addresses.iter().any(|address| address.is_private() && address.octets()[3] == 1) {
        return false;
    }
    let mut row = MIB_IF_ROW2 { InterfaceLuid: adapter.Luid, ..Default::default() };
    let known = unsafe { GetIfEntry2(&mut row) }.0 == 0;
    known && row.InterfaceAndOperStatusFlags._bitfield & 1 == 0 // not a piece of hardware
}

/// {adapter ID: what it is}
fn adapters() -> HashMap<String, Adapter> {
    let mut found = HashMap::new();
    let flags = GAA_FLAG_SKIP_ANYCAST | GAA_FLAG_SKIP_MULTICAST | GAA_FLAG_SKIP_DNS_SERVER | GAA_FLAG_INCLUDE_GATEWAYS;
    let mut size = 16 << 10;
    for _ in 0..4 {
        let mut room = vec![0u64; (size as usize).div_ceil(8)];
        let list = room.as_mut_ptr() as *mut IP_ADAPTER_ADDRESSES_LH;
        match unsafe { GetAdaptersAddresses(AF_INET.0 as u32, flags, None, Some(list), &mut size) } {
            0 => unsafe {
                let mut next = list;
                while let Some(adapter) = next.as_ref() {
                    let mut addresses = Vec::new();
                    let mut entry = adapter.FirstUnicastAddress;
                    while !entry.is_null() {
                        let address = &*((*entry).Address.lpSockaddr as *const SOCKADDR_IN);
                        addresses.push(Ipv4Addr::from(address.sin_addr.S_un.S_addr.to_ne_bytes()));
                        entry = (*entry).Next;
                    }
                    let own_hotspot = is_own_hotspot(adapter, &addresses);
                    let adapter_id = adapter.AdapterName.to_string().unwrap_or_default().to_uppercase();
                    found.insert(adapter_id, Adapter { addresses, vpn: VPN.contains(&adapter.IfType), own_hotspot });
                    next = adapter.Next;
                }
                return found;
            },
            111 => continue, // needs more room, and `size` now says how much
            _ => return found,
        }
    }
    found
}

/// Each network with an IPv4 address right now.
pub fn connected() -> windows::core::Result<Vec<Network>> {
    // The part of Windows that knows may have been restarted since. Then it answers the second time.
    ask().or_else(|_| ask())
}

fn ask() -> windows::core::Result<Vec<Network>> {
    let read = || -> windows::core::Result<Vec<Network>> {
        let kept = MANAGER.with_borrow(|manager| manager.clone());
        let manager = match kept {
            Some(manager) => manager,
            None => {
                let manager: INetworkListManager = unsafe { CoCreateInstance(&NetworkListManager, None, CLSCTX_ALL)? };
                MANAGER.set(Some(manager.clone()));
                manager
            }
        };
        let (mut adapters, mut found) = (adapters(), Vec::new());
        unsafe {
            let connections = manager.GetNetworkConnections()?;
            loop {
                let (mut connection, mut got) = ([None], 0);
                connections.Next(&mut connection, Some(&mut got))?;
                let [Some(connection)] = connection else { break };
                let identity = connection.GetNetwork().and_then(|network| {
                    let kind = match network.GetCategory()? {
                        NLM_NETWORK_CATEGORY_DOMAIN_AUTHENTICATED => COMPANY,
                        NLM_NETWORK_CATEGORY_PRIVATE => HOME,
                        _ => PUBLIC,
                    };
                    let name = String::from_utf16_lossy(&network.GetName()?);
                    Ok((written(network.GetNetworkId()?), name, kind, written(connection.GetAdapterId()?)))
                });
                // An error means it disconnected while we were looking.
                if let Ok((id, name, kind, adapter)) = identity
                    && let Some(adapter) = adapters.get_mut(&adapter.to_uppercase())
                {
                    adapter.own_hotspot = false; // or it would be there twice
                    let network = |&address| Network { id: id.clone(), name: name.clone(), address, kind, vpn: adapter.vpn };
                    found.extend(adapter.addresses.iter().map(network));
                }
            }
        }
        // Windows doesn't count its own hotspot among the networks. It is always the same one: the person's own.
        for address in adapters.into_values().filter(|adapter| adapter.own_hotspot).flat_map(|adapter| adapter.addresses) {
            found.push(Network {
                id: "own-hotspot".into(),
                name: "This laptop's hotspot".into(),
                address,
                kind: PUBLIC,
                vpn: false,
            });
        }
        Ok(found)
    };
    read().inspect_err(|_| MANAGER.set(None)) // start afresh next time
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Says what is there: cargo test -- --nocapture networks
    #[test]
    fn networks_here_are_found() {
        crate::host::prepare_thread();
        for adapter in adapters().into_values() {
            println!("{adapter:?}");
        }
        let found = connected().unwrap();
        println!("{found:#?}");
        assert!(found.iter().all(|network| !network.id.is_empty() && !network.address.is_unspecified()));
    }
}
