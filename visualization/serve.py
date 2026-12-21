#!/usr/bin/env python3
"""Serve the self-contained teaching UI on the local machine."""

import argparse
from functools import partial
from http.server import SimpleHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--port", type=int, default=8765)
    args = parser.parse_args()
    handler = partial(SimpleHTTPRequestHandler, directory=Path(__file__).parent / "web")
    try:
        with ThreadingHTTPServer(("127.0.0.1", args.port), handler) as server:
            print(f"KernelProject 回放地址 http://127.0.0.1:{server.server_port}/", flush=True)
            server.serve_forever()
    except KeyboardInterrupt:
        pass
    except (OSError, OverflowError) as error:
        parser.exit(1, f"无法启动本地服务，检查端口或用 --port 指定其他端口。{error}\n")


if __name__ == "__main__":
    main()
