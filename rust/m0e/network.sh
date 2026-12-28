#!/usr/bin/env bash
# What a Linux machine's network does to UDP between its own addresses. GitHub's
# runners are on more than one cloud, and a relayed call passed on some machines
# and failed on others. Run it before and after a call and compare: counters tell which rule
# or error took the packets.
set -u

show() {
  echo "== $*"
  "$@" 2>&1 || true
}

show ip -br address
show ip -br link
show ip -4 rule
show ip -4 route show table all
show sysctl net.ipv4.ip_local_port_range net.ipv4.ip_local_reserved_ports \
  net.ipv4.conf.all.rp_filter net.ipv4.conf.all.accept_local
show sudo iptables-save -c
show sudo nft list ruleset
# Refused, unread and damaged datagrams.
show nstat -asz UdpInDatagrams UdpOutDatagrams UdpNoPorts UdpInErrors \
  UdpRcvbufErrors UdpSndbufErrors UdpInCsumErrors
