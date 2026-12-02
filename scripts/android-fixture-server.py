#!/usr/bin/env python3
"""Loopback-only, deterministic OpenAI protocol fixture for Android instrumentation."""
import argparse
import json
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer


SAMPLE = "## 测试报告\nARM64 APK 已打包 [M00002]。"


class Handler(BaseHTTPRequestHandler):
    def log_message(self, format, *args):
        pass

    def do_POST(self):
        if self.path not in ("/v1/chat/completions", "/v1/responses"):
            self.send_error(404)
            return
        if self.headers.get("Authorization") != "Bearer fixture-key":
            self.send_error(401)
            return
        try:
            length = int(self.headers["Content-Length"])
            if not 0 < length < 2_000_000:
                raise ValueError("Invalid fixture request size")
            body = json.loads(self.rfile.read(length))
            if body["model"] != "android-fixture" or body["stream"] is not True:
                raise ValueError("Invalid fixture configuration")
            chat = self.path.endswith("chat/completions")
            content = body["messages"][-1]["content"] if chat else body["input"][0]["content"]
            image_type = "image_url" if chat else "input_image"
            position = next(index for index, part in enumerate(content) if part["type"] == image_type)
            if position < 2 or "进度图" not in content[position - 1]["text"]:
                raise ValueError("Image was not sent in message order")
            image_url = content[position]["image_url"]
            if chat:
                image_url = image_url["url"]
            if not image_url.startswith("data:image/jpeg;base64,"):
                raise ValueError("Image was not normalized")
        except (KeyError, StopIteration, ValueError, TypeError):
            self.send_error(400)
            return

        if chat:
            events = [
                {"choices": [{"delta": {"content": SAMPLE}}]},
                {"choices": [], "usage": {"prompt_tokens": 24, "completion_tokens": 5}},
                "[DONE]",
            ]
        else:
            events = [
                {"type": "response.output_text.delta", "delta": SAMPLE},
                {"type": "response.completed", "response": {
                    "status": "completed",
                    "output": [{"type": "message", "content": [{"type": "output_text", "text": SAMPLE}]}],
                    "usage": {"input_tokens": 24, "output_tokens": 5},
                }},
            ]
        self.send_response(200)
        self.send_header("Content-Type", "text/event-stream")
        self.end_headers()
        for event in events:
            data = event if isinstance(event, str) else json.dumps(event, ensure_ascii=False)
            self.wfile.write(("data: " + data + "\n\n").encode("utf-8"))
            self.wfile.flush()


if __name__ == "__main__":
    parser = argparse.ArgumentParser()
    parser.add_argument("--port", type=int, default=17890)
    args = parser.parse_args()
    with ThreadingHTTPServer(("127.0.0.1", args.port), Handler) as server:
        server.serve_forever()
