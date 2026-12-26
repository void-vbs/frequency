// Development server for the interface: node desktop/ui-dev/serve.mjs [port]
// It serves desktop/ui on localhost only and injects the mock backend, so nothing
// from this folder reaches the packaged app. Same CSP idea as the real one.
import { createServer } from 'node:http';
import { readFile } from 'node:fs/promises';
import { dirname, extname, join, normalize, sep } from 'node:path';
import { fileURLToPath } from 'node:url';

const here = dirname(fileURLToPath(import.meta.url));
const root = join(here, '..', 'ui');
const port = Number(process.argv[2] ?? 4173);
const types = {
  '.html': 'text/html; charset=utf-8', '.css': 'text/css; charset=utf-8', '.js': 'text/javascript; charset=utf-8',
  '.svg': 'image/svg+xml', '.woff2': 'font/woff2', '.png': 'image/png', '.txt': 'text/plain; charset=utf-8',
};
const csp = "default-src 'self'; script-src 'self'; style-src 'self'; img-src 'self' data: blob:; media-src blob:; font-src 'self'";

createServer(async (req, res) => {
  const path = decodeURIComponent(new URL(req.url, 'http://localhost').pathname);
  const mock = path === '/__dev/mock.js';
  const file = mock ? join(here, 'mock.js') : normalize(join(root, path === '/' ? 'index.html' : path));
  if (!mock && !file.startsWith(root + sep)) return res.writeHead(403).end();
  try {
    let body = await readFile(file);
    if (file.endsWith('index.html')) {
      body = String(body).replace('</head>', '  <script src="/__dev/mock.js"></script>\n</head>');
    }
    res.writeHead(200, {
      'content-type': types[extname(file)] ?? 'application/octet-stream',
      'content-security-policy': csp,
      'cache-control': 'no-store',
    }).end(body);
  } catch {
    res.writeHead(404).end();
  }
}).listen(port, '127.0.0.1', () => console.log(`http://localhost:${port}/?state=connected`));
