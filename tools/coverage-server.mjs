import child_process from 'node:child_process'
import fs from 'node:fs'
import fsPromises from 'node:fs/promises'
import http from 'node:http'
import path from 'node:path'
import process from 'node:process'
import url from 'node:url'

const repoRoot = path.resolve(url.fileURLToPath(new URL('..', import.meta.url)))
const reportDirectory = path.resolve(repoRoot, 'target/llvm-cov/html')
const port = Number.parseInt(process.env.COVERAGE_PORT ?? '4173', 10)

if (!Number.isInteger(port) || port < 1 || port > 65535) {
  console.error(`Invalid COVERAGE_PORT: ${process.env.COVERAGE_PORT}`)
  process.exit(1)
}

const contentTypes = {
  '.css': 'text/css; charset=utf-8',
  '.gif': 'image/gif',
  '.html': 'text/html; charset=utf-8',
  '.ico': 'image/x-icon',
  '.js': 'text/javascript; charset=utf-8',
  '.json': 'application/json; charset=utf-8',
  '.png': 'image/png',
  '.svg': 'image/svg+xml',
  '.txt': 'text/plain; charset=utf-8',
  '.xml': 'application/xml; charset=utf-8',
}

async function main() {
  await fsPromises.mkdir(reportDirectory, { recursive: true })

  const coverage = child_process.spawnSync(
    'cargo',
    [
      'llvm-cov',
      '--locked',
      '--workspace',
      '--all-targets',
      '--no-fail-fast',
      '--html',
      '--output-dir',
      path.resolve(repoRoot, 'target/llvm-cov'),
    ],
    {
      cwd: repoRoot,
      stdio: 'inherit',
    },
  )

  if (coverage.error) {
    console.error(`Unable to run cargo llvm-cov: ${coverage.error.message}`)
    process.exit(1)
  }

  if (coverage.status !== 0) {
    process.exit(coverage.status ?? 1)
  }

  const server = http.createServer(async (request, response) => {
    if (request.method !== 'GET' && request.method !== 'HEAD') {
      response.writeHead(405, { Allow: 'GET, HEAD' })
      response.end('Method Not Allowed')
      return
    }

    try {
      const requestUrl = new URL(request.url ?? '/', 'http://127.0.0.1')
      const requestPath = decodeURIComponent(requestUrl.pathname)
      const relativePath = requestPath === '/' ? 'index.html' : requestPath.slice(1)
      const filePath = path.resolve(reportDirectory, relativePath)

      if (
        path.relative(reportDirectory, filePath).startsWith('..')
        || path.resolve(filePath) !== filePath
      ) {
        response.writeHead(403)
        response.end('Forbidden')
        return
      }

      const fileStats = await fsPromises.stat(filePath)
      if (!fileStats.isFile()) {
        response.writeHead(404)
        response.end('Not Found')
        return
      }

      response.writeHead(200, {
        'Content-Length': fileStats.size,
        'Content-Type':
          contentTypes[path.extname(filePath).toLowerCase()]
          ?? 'application/octet-stream',
      })

      if (request.method === 'HEAD') {
        response.end()
      }
      else {
        fs.createReadStream(filePath).pipe(response)
      }
    }
    catch (error) {
      if (error?.code === 'ENOENT') {
        response.writeHead(404)
        response.end('Not Found')
        return
      }

      console.error(error)
      if (!response.headersSent) {
        response.writeHead(500)
      }
      response.end('Internal Server Error')
    }
  })

  server.on('error', (error) => {
    console.error(`Unable to start coverage server on port ${port}: ${error.message}`)
    process.exitCode = 1
  })

  server.listen(port, '127.0.0.1', () => {
    process.stdout.write(`Rust coverage report: http://127.0.0.1:${port}/\n`)
    process.stdout.write('Press Ctrl-C to stop the server.\n')
  })

  function shutdown() {
    server.close(() => process.exit(0))
  }

  process.once('SIGINT', shutdown)
  process.once('SIGTERM', shutdown)
}

void main().catch((error) => {
  console.error(error)
  process.exitCode = 1
})
