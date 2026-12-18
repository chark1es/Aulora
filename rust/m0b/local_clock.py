"""Linux diagnostics only. Isolate the Host clock from the proxy event loop."""
import socket
import time


def serve():
    with socket.socket(socket.AF_INET, socket.SOCK_DGRAM) as clock:
        clock.bind(("127.0.0.1", 38444))
        while True:
            data, peer = clock.recvfrom(9)
            stamp = time.monotonic_ns()
            if data == b"clock-v1":
                clock.sendto(stamp.to_bytes(8, "big"), peer)


if __name__ == "__main__":
    serve()
