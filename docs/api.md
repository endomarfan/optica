# Optica HTTP API

Base URL for a local server: `http://127.0.0.1:8080`.

The API accepts PNG, JPEG, WebP, AVIF, and HEIC input. Output formats are `jpeg`, `png`, `webp`, and `avif`; HEIC is input-only.

## Authentication

Authentication is active only when the trimmed `OPTICA_TOKEN` value is nonempty when the server starts. A missing or whitespace-only value disables it.

When it is set, send either:

```text
Authorization: Bearer <token>
```

or:

```text
X-Optica-Token: <token>
```

The token is required for:

- `POST /api/v1/optimizations`
- `POST /api/v1/optimizations/batch`
- legacy aliases `POST /api/optimize` and `POST /api/batch`

These endpoints remain public:

- `GET /api/v1/health`
- `GET /api/v1/metrics`
- `GET /api/v1/config`

Legacy `GET /health` and `GET /metrics` also remain public.

Errors use HTTP 401 with an error envelope and `WWW-Authenticate: Bearer`.

## CORS

No cross-origin grant is emitted by default. Browser use from the bundled same-origin UI does not need one. Set `OPTICA_CORS_ORIGINS` to a comma-separated origin list or exactly `*` before starting the server.

## Limits

- 50 MiB (52,428,800 bytes) per uploaded file.
- At most 20 `file` parts per request.
- At most 51 MiB for the entire HTTP request body at transport level, including multipart headers, boundaries, and non-file fields. The extra 1 MiB is slack so one exact 50 MiB file is not rejected merely because multipart framing exists.
- At most 4 concurrent requests buffering uploads and 2 concurrent optimization jobs.
- Decoded images are capped at 100 megapixels.
- Busy concurrency returns HTTP 503 with `Retry-After: 2` when rejection happens before work starts.

## Multipart fields

Both optimize endpoints accept `multipart/form-data`.

| Field | Meaning |
|---|---|
| `file` | Image file part. Repeat it for batch requests. The single endpoint requires exactly one. |
| `format` | `auto`, `jpeg`/`jpg`, `png`, `webp`, or `avif`. Empty or `auto` keeps the automatic format decision. |
| `quality` | Integer 0–100 in the API parser. The CLI exposes 1–100. |
| `smart` | Boolean (`1`, `true`, or `yes` are true). |
| `lossless` | Boolean; enables lossless/near-lossless modes where supported. |
| `max_edge` | Positive integer resize limit, or `0`/empty to clear the configured resize. |
| `hdr` | `auto`, `passthrough`, `reencode`, or `sdr`. |
| `glitch` | API-only demonstration preprocessing switch that rotates RGB channels. It is not exposed by the product CLI. |

Unknown fields are ignored.

## `POST /api/v1/optimizations`

Optimizes exactly one file.

Success response:

- HTTP 200.
- Body: optimized image bytes.
- `Content-Type`: the output image MIME type.
- `Cache-Control: no-store`.
- `X-Optimization-Result`: compact JSON metadata.

Metadata shape:

```json
{
  "original_format": "jpeg",
  "output_format": "jpeg",
  "original_size": 1000,
  "optimized_size": 500,
  "compression_ratio": 2.0,
  "savings_percent": 50.0,
  "duration_ms": 12
}
```

Example:

```bash
curl --fail --silent --show-error \
  -X POST http://127.0.0.1:8080/api/v1/optimizations \
  -H "Authorization: Bearer $OPTICA_TOKEN" \
  -F "file=@photo.jpg" \
  -F "format=auto" \
  -F "quality=75" \
  -F "smart=true" \
  -o photo-optimized.jpg \
  -D headers.txt
```

Omit the authorization header when `OPTICA_TOKEN` is not set. The output filename above is just a curl example; the server does not choose it.

Legacy alias: `POST /api/optimize` with the same multipart shape.

## `POST /api/v1/optimizations/batch`

Optimizes up to 20 files. The response is JSON metadata/errors/totals only; optimized image bytes are **not** included. Use the single endpoint for downloads.

Success response shape:

```json
{
  "total_original_size": 1000,
  "total_optimized_size": 500,
  "total_savings_percent": 50.0,
  "files": [
    {
      "name": "photo.jpg",
      "original_format": "jpeg",
      "output_format": "jpeg",
      "original_size": 1000,
      "optimized_size": 500,
      "compression_ratio": 2.0,
      "savings_percent": 50.0,
      "duration_ms": 12
    }
  ],
  "errors": [],
  "total_duration_ms": 12
}
```

Totals include only successful files.

Per-file errors appear in `errors` as:

```json
{
  "name": "bad.png",
  "error": {
    "code": "decode_failed",
    "message": "Failed to decode image",
    "details": [
      {
        "field": "file",
        "message": "Failed to decode image",
        "code": "decode_failed"
      }
    ]
  }
}
```

Example:

```bash
curl --fail --silent --show-error \
  -X POST http://127.0.0.1:8080/api/v1/optimizations/batch \
  -H "Authorization: Bearer $OPTICA_TOKEN" \
  -F "file=@one.jpg" \
  -F "file=@two.png" \
  -F "format=auto" \
  -F "smart=true"
```

Legacy alias: `POST /api/batch` with the same multipart shape.

## `GET /api/v1/config`

Returns non-secret engine defaults and limit information:

```json
{
  "version": "0.1.0",
  "quality": 75,
  "smart": true,
  "default_output": "auto",
  "max_edge": null,
  "png_quantize": true,
  "jpeg_two_pass": false,
  "webp_two_pass": false,
  "hdr": "auto",
  "max_upload_bytes": 52428800,
  "max_concurrent_jobs": 2,
  "auth_required": false
}
```

## `GET /api/v1/metrics`

Returns process-lifetime counters:

```json
{
  "total_successes": 0,
  "total_bytes_saved": 0
}
```

Only successful optimizations are counted.

## `GET /api/v1/health`

Returns:

```json
{
  "status": "ok",
  "version": "0.1.0"
}
```

## Error envelope

Validation and processing failures use JSON shaped like:

```json
{
  "error": {
    "code": "unsupported_format",
    "message": "Unrecognized image format (expected PNG, JPEG, WebP, AVIF, or HEIC)",
    "details": [
      {
        "field": "file",
        "message": "File magic does not match a supported image type",
        "code": "unsupported_format"
      }
    ]
  }
}
```

Common status codes are 400 for malformed requests, 401 for missing/invalid tokens, 422 for validation and decode failures, 503 for concurrency limits, and 500 for unexpected internal failures. Multipart bodies over the transport limit are rejected before processing; the exact status can depend on which limit is hit.
