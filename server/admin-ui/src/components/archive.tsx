import { useState } from "react"
import { Button } from "@/components/ui/button"
import { Input } from "@/components/ui/input"
import { Label } from "@/components/ui/label"
import { Switch } from "@/components/ui/switch"
import { ErrorBox, Field, Mono, Section, Tone } from "@/components/common"
import { SecretField } from "@/components/secret-field"
import { call, proc, select } from "@/lib/api"
import { ago } from "@/lib/format"
import { tryAct, useAsync } from "@/lib/hooks"
import { useAllowed } from "@/lib/roles"

/** `archive_state` as the page reads it. */
type ArchiveState = {
  settings_json: string
  boundary_day: number
  archived: number
  files: number
  late_events: number
  last_run_micros: number
  last_ok_micros: number
  last_error: string
  retry_at_micros: number
  config_error: boolean
}

type ArchiveSettings = { enabled: boolean; endpoint: string; region: string; bucket: string; prefix: string; after_days: number }

const EMPTY: ArchiveSettings = { enabled: false, endpoint: "", region: "", bucket: "", prefix: "purser-archive", after_days: 400 }
const KEY = "archive_s3_access_key"

function parse(json: string | undefined): ArchiveSettings {
  try {
    return json ? { ...EMPTY, ...JSON.parse(json) } : EMPTY
  } catch {
    return EMPTY
  }
}

/** A day number (days since 1970-01-01) as YYYY-MM-DD. */
function day(n: number): string {
  return new Date(n * 86_400_000).toISOString().slice(0, 10)
}

/**
 * Old closed ledger rows moved to S3-compatible storage (docs/archive.md): the settings, the key
 * and where the archive stands.
 */
export function ArchiveSection() {
  const configure = useAllowed("configure", true)
  const secrets = useAllowed("secrets", true)
  const { data, error, loading, reload } = useAsync(async () => {
    const [state] = await select<ArchiveState>({ table: "archive_state" })
    const keys = await select<{ key: string }>({ table: "credential", columns: ["key"] })
    return { state, hasKey: keys.some((k) => k.key === `default/${KEY}`) }
  })
  const [draft, setDraft] = useState<ArchiveSettings | null>(null)
  const [key, setKey] = useState("")
  const [testing, setTesting] = useState(false)
  const state = data?.state
  const form = draft ?? parse(state?.settings_json)
  const set = (patch: Partial<ArchiveSettings>) => setDraft({ ...form, ...patch })
  const save = async () => {
    const value = { ...form, after_days: Number(form.after_days) || 400 }
    if (value.enabled && !parse(state?.settings_json).enabled && !confirm(`Turn the archive on? Closed purchases unchanged for ${value.after_days} days leave the database once they are stored in ${value.bucket}.`)) return
    if ((await tryAct(() => call("admin_set_archive", JSON.stringify(value)), "Saved")) !== undefined) {
      setDraft(null)
      reload()
    }
  }
  const saveKey = async () => {
    if ((await tryAct(() => call("admin_set_credential", "default", KEY, key.trim()), "Key saved")) !== undefined) {
      setKey("")
      reload()
    }
  }
  const test = async () => {
    setTesting(true)
    try {
      await tryAct(() => proc<{ status: number; key: string }>("admin_archive_test"), "The storage took a test file")
    } finally {
      setTesting(false)
    }
  }
  const saved = parse(state?.settings_json)
  const status = !saved.enabled ? <Tone tone="muted">off</Tone> : state?.config_error ? <Tone tone="bad">stopped</Tone> : state?.last_error ? <Tone tone="warn">retrying</Tone> : <Tone tone="ok">on</Tone>
  return (
    <Section
      title="Archive"
      description={<>Closed purchases (consumables, old renewals) unchanged for this many days move to S3-compatible storage (AWS S3, Cloudflare R2, Backblaze B2, MinIO) and leave the database. Revenue totals stay; players and stores cannot get them granted again. The key needs only permission to put objects.</>}
      className="lg:col-span-2"
    >
      {error && <ErrorBox error={error} />}
      <div className="flex flex-wrap items-center gap-3 text-sm">
        {loading ? "…" : status}
        {state && state.archived > 0 && <span>{state.archived.toLocaleString()} purchases in {state.files.toLocaleString()} files</span>}
        {state && state.boundary_day > 0 && <span className="text-muted-foreground">archived before {day(state.boundary_day)}</span>}
        {state && state.last_ok_micros > 0 && <span className="text-muted-foreground">last file {ago(state.last_ok_micros)}</span>}
        {state && state.late_events > 0 && <span className="text-muted-foreground">{state.late_events} store events about archived purchases</span>}
      </div>
      {state?.last_error && <p className="mt-2 text-xs text-destructive">Last error: <Mono>{state.last_error}</Mono>{state.config_error && " — fix the settings or the key, then save to start again."}</p>}
      <div className="mt-4 grid gap-3 sm:grid-cols-2">
        <Field label="Endpoint"><Input className="font-mono text-xs" placeholder="https://s3.eu-central-1.amazonaws.com" value={form.endpoint} disabled={!configure} onChange={(e) => set({ endpoint: e.target.value })} /></Field>
        <Field label="Region"><Input className="font-mono text-xs" placeholder="us-east-1 (auto for R2)" value={form.region} disabled={!configure} onChange={(e) => set({ region: e.target.value })} /></Field>
        <Field label="Bucket"><Input className="font-mono text-xs" value={form.bucket} disabled={!configure} onChange={(e) => set({ bucket: e.target.value })} /></Field>
        <Field label="Folder in the bucket"><Input className="font-mono text-xs" value={form.prefix} disabled={!configure} onChange={(e) => set({ prefix: e.target.value })} /></Field>
        <Field label="Archive after (days, 180-3650)"><Input inputMode="numeric" value={String(form.after_days)} disabled={!configure} onChange={(e) => set({ after_days: Number(e.target.value) })} /></Field>
        <div className="flex items-end gap-2 pb-2">
          <Switch id="archive-enabled" checked={form.enabled} disabled={!configure} onCheckedChange={(enabled) => set({ enabled })} />
          <Label htmlFor="archive-enabled" className="text-sm">Archive old purchases</Label>
        </div>
      </div>
      {configure && (
        <div className="mt-3 flex flex-wrap gap-2">
          <Button disabled={loading || !!error || !form.bucket} onClick={save}>Save</Button>
          <Button variant="outline" disabled={testing || !saved.bucket} onClick={test}>{testing ? "Testing…" : "Test"}</Button>
        </div>
      )}
      {secrets && (
        <div className="mt-4">
          <Field label={<>Access key <Tone tone={data?.hasKey ? "ok" : "muted"}>{data?.hasKey ? "set" : "not set"}</Tone></>} hint="ACCESS_KEY_ID:SECRET_ACCESS_KEY">
            <div className="flex gap-2">
              <SecretField value={key} onChange={setKey} placeholder={data?.hasKey ? "Paste a new key to replace it" : "ACCESS_KEY_ID:SECRET_ACCESS_KEY"} />
              <Button variant="outline" disabled={!key.trim()} onClick={saveKey}>Save key</Button>
            </div>
          </Field>
        </div>
      )}
    </Section>
  )
}
