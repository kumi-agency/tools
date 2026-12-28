
import os
import socket
import sys
import threading
import time

port, target, folder = int(sys.argv[1]), int(sys.argv[2]), sys.argv[3]
connections = []
closed = frozen = False
received = 0


def carry(source, to, comes_back):
    global received
    dead = False
    try:
        while piece := source.recv(65536):
            dead = dead or frozen
            if not dead:
                received += comes_back * len(piece)
                to.sendall(piece)
    except OSError:
        pass
    end(to)


def end(connection):
    try:
        connection.shutdown(socket.SHUT_RDWR)
    except OSError:
        pass


def obey():
    global closed, frozen
    order = os.path.join(folder, "do")
    while True:
        time.sleep(0.01)
        try:
            word = open(order).read().strip()
            os.remove(order)
        except FileNotFoundError:
            continue
        if word == "open":
            closed = frozen = False
        elif word == "freeze":
            frozen = True
        elif word in ("cut", "close"):
            closed = closed or word == "close"
            while connections:
                end(connections.pop())
        with open(os.path.join(folder, "received"), "w") as file:
            file.write(str(received))
        open(os.path.join(folder, "done"), "w").close()


threading.Thread(target=obey, daemon=True).start()
listener = socket.create_server(("127.0.0.1", port))
while True:
    near, _ = listener.accept()
    if closed:
        near.close()
        continue
    far = socket.create_connection(("127.0.0.1", target))
    for one in near, far:
        one.setsockopt(socket.IPPROTO_TCP, socket.TCP_NODELAY, 1)
    connections.extend([near, far])
    threading.Thread(target=carry, args=(near, far, 0), daemon=True).start()
    threading.Thread(target=carry, args=(far, near, 1), daemon=True).start()
