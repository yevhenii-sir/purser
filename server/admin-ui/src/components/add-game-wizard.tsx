import { Fragment, useCallback, useRef, useState, type ReactNode } from "react"
import { CheckIcon, ClipboardPasteIcon, DownloadIcon, PlusIcon, Trash2Icon } from "lucide-react"
import { toast } from "sonner"
import { Button } from "@/components/ui/button"
import { Checkbox } from "@/components/ui/checkbox"
import { Dialog, DialogContent, DialogDescription, DialogFooter, DialogHeader, DialogTitle } from "@/components/ui/dialog"
import { Input } from "@/components/ui/input"
import { Label } from "@/components/ui/label"
import { Select, SelectContent, SelectItem, SelectTrigger, SelectValue } from "@/components/ui/select"
import { Separator } from "@/components/ui/separator"
import { Textarea } from "@/components/ui/textarea"
import { AccountSelect } from "@/components/account-select"
import { CatalogPicker, type PickedProduct } from "@/components/catalog-picker"
import { CopyField, DialogBody, ErrorBox, Field, Loading, Tone } from "@/components/common"
import { DeliveryFields } from "@/components/delivery-fields"
import { ReportView } from "@/components/report"
import { SecretField } from "@/components/secret-field"
import { call, createIdentity as newIdentity, genSecret, proc, publicRoute, select } from "@/lib/api"
import { accountsOf, appsChanged, useApps, type AppGroup } from "@/lib/apps"
import { checkBuilds, reportUrls } from "@/lib/checks"
import { DELIVERY_DEFAULTS, type DeliverySettings } from "@/lib/delivery"
import { ownSecretScope } from "@/lib/secrets"
import { buildKey, buildLabel, platformById, storeById, storeOf, storesFor, usablePlatforms, type StoreInfo } from "@/lib/stores"
import { errorText } from "@/lib/format"
import { gameKeyOf, type ParsedUnityConfig, parseUnityConfig, productIdIn, suggestGameKey, toUnityConfig } from "@/lib/unity-config"
import type { CatalogRow, GameApp, Kind, Platform, Product, Report } from "@/lib/types"
import { catalogIdOf, KINDS } from "@/lib/types"
import { cn } from "@/lib/utils"
import { useAllowed } from "@/lib/roles"

const STEPS = ["App", "Delivery", "Store keys", "Products", "Check"]

function reducerSnippet(identity: string) {
  return `// Rust module of the app database: the billing calls these reducers
const BILLING_IDENTITY_HEX: &str = "${identity || "<billing identity>"}";

#[spacetimedb::reducer]
pub fn billing_grant(ctx: &ReducerContext, ev: BillingEvent) -> Result<(), String> {
    if ctx.sender() != Identity::from_hex(BILLING_IDENTITY_HEX).unwrap() { return Err("unauthorized".into()); }
    // idempotent: apply each (ev.transaction_id, ev.event) once; owned products as state
    Ok(())
}
// billing_revoke: same signature; BillingEvent: see docs/game-integration.md`
}

/** One build of the app: an app id in one store, published from a developer account. */
interface Build {
  /** The build's id in its store; its key is `{store}:{store_app_id}` ([`keyOf`]). */
  store_app_id: string
  platform: Platform
  /** Store id (registry); fixed by the platform unless it has several (web). */
  store: string
  account: string
  /** Receives the products of step 4. */
  products: boolean
}

function newBuild(platform: string, account = "default"): Build {
  return { store_app_id: "", platform: platform as Platform, store: storesFor(platform)[0]?.id || "", account, products: true }
}

interface WizardState extends DeliverySettings {
  /** Display name (`app_profile`); the app key follows it until the key is edited. */
  name: string
  game_key: string
  /** Rows without an app id are ignored. */
  builds: Build[]
  identity: string
  products: PickedProduct[]
}

const INITIAL: WizardState = {
  ...DELIVERY_DEFAULTS, name: "", game_key: "", builds: [newBuild("android"), newBuild("ios")], delivery: "spacetimedb",
  spacetime_db: "", webhook_url: "", identity: "", products: [],
}

/** Store keys entered in step 3, per store and developer account. */
const keyId = (store: string, account: string, name: string) => `${store}|${account}|${name}`

/** Where a store key of a group comes from now: its own (the account's, the builds' or, for the
 * default account, default's), only the shared default of another account, or nowhere. */
type KeySource = "own" | "inherited" | "none"

/** A secret of a step, with whether it is stored already. */
function SecretInput({ label, value, onChange, isSet, file, hint }: {
  label: string
  value: string
  onChange: (v: string) => void
  isSet: boolean | KeySource
  file?: boolean
  hint?: ReactNode
}) {
  const source: KeySource = isSet === true ? "own" : isSet === false ? "none" : isSet
  return (
    <Field
      label={
        <span className="flex flex-wrap items-center gap-2">
          {label}
          {source === "own" && <Tone tone="ok">set, leave empty to keep</Tone>}
          {source === "inherited" && (
            <span title="Only default has this key: it is another account's. The value typed here is saved for this account only.">
              <Tone tone="warn">from default: another account's key</Tone>
            </span>
          )}
        </span>
      }
      hint={hint}
    >
      <SecretField value={value} onChange={onChange} file={file} />
    </Field>
  )
}

/** `existing`: run the wizard again on an app (e.g. to add a build). `onClose(key, changed)` gets
 * the app key when the wizard was finished, and `changed` when any step saved something. */
export function AddGameWizard({ open, existing, onClose }: { open: boolean; existing?: AppGroup; onClose: (key?: string, changed?: boolean) => void }) {
  const changed = useRef(false)
  const close = (key?: string) => {
    onClose(key, changed.current)
    changed.current = false
  }
  return (
    <Dialog open={open} onOpenChange={(o) => !o && close()}>
      <DialogContent className="sm:max-w-3xl">{open && <Wizard existing={existing} onClose={close} onChange={() => { changed.current = true }} />}</DialogContent>
    </Dialog>
  )
}

function Wizard({ existing, onClose, onChange }: { existing?: AppGroup; onClose: (key?: string) => void; onChange: () => void }) {
  const [step, setStep] = useState(0)
  const [w, setW] = useState<WizardState>(() =>
    existing
      ? {
          ...INITIAL, game_key: existing.key, name: existing.name === existing.key ? "" : existing.name,
          builds: existing.apps.map((a) => ({ store_app_id: a.store_app_id, platform: a.platform, store: storeOf(a).id, account: a.account || "default", products: true })),
        }
      : INITIAL)
  const [busy, setBusy] = useState(false)
  /** The app's builds when the wizard opened (ones taken out of the list are deleted on Next). */
  const savedBuilds: GameApp[] = existing?.apps || []
  /** The key was typed (or the app exists): the name no longer changes it. */
  const [keyTyped, setKeyTyped] = useState(!!existing)
  const savedName = useRef(existing && existing.name !== existing.key ? existing.name : "")
  /** Keys need the secrets capability: an editor sets up the app, and an admin adds the keys later. */
  const canKeys = useAllowed("secrets")
  const [creds, setCreds] = useState<Set<string> | null>(null)
  const [token, setToken] = useState("")
  const [keys, setKeys] = useState<Record<string, string>>({})
  const [generated, setGenerated] = useState<Record<string, string>>({})
  const [catalog, setCatalog] = useState<CatalogRow[] | null>(null)
  const [catalogPick, setCatalogPick] = useState<PickedProduct[]>([])
  const [idHint, setIdHint] = useState<ReactNode>(null)
  const [reports, setReports] = useState<{ reports: Report[]; base: string } | null>(null)

  const set = <K extends keyof WizardState>(k: K, v: WizardState[K]) => setW((s) => ({ ...s, [k]: v }))
  const apps = (s = w) => s.builds.filter((b) => b.store_app_id.trim())
  /** A build's key: what its secrets, products and reports are filed under. */
  const keyOf = (b: Build) => buildKey(b.store, b.store_app_id.trim())
  const known = useApps().apps
  const allAccounts = accountsOf(known || [])
  const storeOfBuild = (b: Build): StoreInfo => storeOf(b)
  const has = (name: string, b: Build) => !!creds && [keyOf(b), b.account || "default", "default"].some((s) => creds.has(`${s}/${name}`))
  /** Where `name` comes from for the builds of a key group (see `KeySource`). */
  const sourceOf = (name: string, account: string, builds: Build[]): KeySource => {
    if (!creds) return "none"
    let inherited = false
    for (const b of builds) {
      const acc = b.account || "default"
      if (creds.has(`${keyOf(b)}/${name}`) || (acc !== "default" && creds.has(`${acc}/${name}`))) continue
      if (!creds.has(`default/${name}`)) return "none"
      if (account !== "default") inherited = true
    }
    return inherited ? "inherited" : "own"
  }
  /** Builds outside this wizard that read `name` from default: saving it there changes their key. */
  const defaultUsers = (name: string) => {
    if (!creds?.has(`default/${name}`)) return []
    const here = new Set(apps().map(keyOf))
    return (known || []).filter((a) => {
      const acc = a.account || "default"
      return !here.has(a.app_id)
        && storeOf(a).secrets.some((s) => s.name === name)
        && !creds.has(`${a.app_id}/${name}`)
        && !(acc !== "default" && creds.has(`${acc}/${name}`))
    })
  }
  const setBuild = (i: number, patch: Partial<Build>) => setW((s) => ({ ...s, builds: s.builds.map((b, j) => (j === i ? { ...b, ...patch } : b)) }))
  /** Store keys to ask for: one group per store and developer account. */
  const keyGroups = () => {
    const out: { store: StoreInfo; account: string; builds: Build[] }[] = []
    for (const b of apps()) {
      const store = storeOfBuild(b)
      const g = out.find((x) => x.store.id === store.id && x.account === b.account)
      if (g) g.builds.push(b)
      else out.push({ store, account: b.account || "default", builds: [b] })
    }
    return out
  }
  const onCatalogPick = useCallback((p: PickedProduct[]) => setCatalogPick(p), [])

  const saveSecret = async (scope: string, name: string, value: string) => {
    if (!value.trim() || !canKeys) return
    onChange()
    await call("admin_set_credential", scope, name, value.trim())
    setCreds((c) => new Set([...(c || []), `${scope}/${name}`]))
  }

  /** Checks every build at once. `appleTest`: also ask Apple for a test notification (App Store builds). */
  const runChecks = async (s = w, appleTest = false) => {
    setReports(null)
    onChange()
    const ids = apps(s).filter((b) => !appleTest || storeOfBuild(b).id === "apple").map(keyOf)
    const [base, out] = await Promise.all([publicRoute(), checkBuilds(ids, appleTest)])
    // An Apple test only re-checks the App Store builds: keep the other reports.
    const merged = appleTest && reports ? reports.reports.map((r) => out.find((o) => o.app_id === r.app_id) || r) : out
    setReports({ reports: merged, base })
  }
  const hasAppleBuild = apps().some((b) => storeOfBuild(b).id === "apple")

  const next = async () => {
    setBusy(true)
    try {
      if (step === 0) {
        const builds = apps()
        if (!builds.length) throw new Error("Enter the app id of at least one build")
        for (const b of builds) if (!b.store) throw new Error(`Pick a store for the ${platformById(b.platform)?.name || b.platform} build`)
        // Builds of different stores may share an id; two builds of one store may not.
        const keys = builds.map(keyOf)
        const dup = keys.find((k, i) => keys.indexOf(k) !== i)
        if (dup) throw new Error(`Two ${storeById(dup.split(":")[0])?.name || ""} builds are ${dup.slice(dup.indexOf(":") + 1)}: a store has one build per id`)
        if (builds.some((b) => /[/:?&# ]/.test(b.store_app_id.trim()))) throw new Error("App ids must not contain '/', ':', '?', '&', '#' or spaces")
        // Saved builds taken out of the list (removed, or their id cleared or changed) are deleted, once confirmed.
        const removed = savedBuilds.filter((a) => !keys.includes(a.app_id) && (known || []).some((k) => k.app_id === a.app_id))
        if (removed.length) {
          const names = removed.map((a) => `${buildLabel(a)} ${a.store_app_id}`).join(", ")
          if (!window.confirm(`Delete ${removed.length === 1 ? "the build" : "the builds"} ${names}? ${removed.length === 1 ? "Its" : "Their"} products and purchase ledger are kept.`)) return
          for (const a of removed) await call("admin_delete_game_app", a.app_id)
          onChange()
          appsChanged()
        }
        const s = {
          ...w,
          builds: w.builds.map((b) => ({ ...b, store_app_id: b.store_app_id.trim(), account: b.account || "default" })),
          game_key: w.game_key || suggestGameKey(builds.map((b) => b.store_app_id.trim())),
        }
        const firstApp = apps(s)[0] ? keyOf(apps(s)[0]) : ""
        const [products, credRows] = await Promise.all([
          s.products.length ? Promise.resolve([] as Product[]) : select<Product>({ table: "product", where: { column: "app_id", equals: firstApp } }),
          select<{ key: string }>({ table: "credential", columns: ["key"] }),
        ])
        const existing: GameApp[] = known || []
        setCreds(new Set(credRows.map((c) => c.key)))
        for (const a of apps(s)) {
          const e = existing.find((x) => x.app_id === keyOf(a))
          if (e) Object.assign(s, { delivery: e.delivery, spacetime_url: e.spacetime_url || s.spacetime_url, spacetime_db: e.spacetime_db, grant_reducer: e.grant_reducer, revoke_reducer: e.revoke_reducer, webhook_url: e.webhook_url })
        }
        if (!s.products.length) {
          const firstStore = apps(s)[0]?.store || ""
          s.products = products
            .filter((p) => p.app_id === firstApp)
            .map((p) => ({
              product_id: catalogIdOf(p), kind: p.kind, price_micros: Number(p.price_micros), currency: p.currency,
              ...(p.product_id !== catalogIdOf(p) ? { store_ids: { [firstStore]: p.product_id } } : {}),
              ...(p.period ? { period: p.period } : {}),
            }))
        }
        setW(s)
      } else if (step === 1) {
        // Every build needs the delivery key: saved where it replaces no key other apps use (`ownSecretScope`).
        const scopes = (name: string, builds: Build[]) => [...new Set(builds.map((b) => ownSecretScope(name, { app_id: keyOf(b), account: b.account }, creds || new Set())))]
        onChange()
        if (w.delivery === "spacetimedb") for (const scope of scopes("spacetime_token", apps())) await saveSecret(scope, "spacetime_token", token)
        for (const a of apps()) {
          await call("admin_upsert_game_app", JSON.stringify({
            store_app_id: a.store_app_id, platform: a.platform, store: a.store, game_key: w.game_key, account: a.account || "default", delivery: w.delivery,
            spacetime_url: w.delivery === "spacetimedb" ? w.spacetime_url : "", spacetime_db: w.spacetime_db,
            grant_reducer: w.grant_reducer, revoke_reducer: w.revoke_reducer, webhook_url: w.webhook_url,
          }))
        }
        if (w.name.trim() !== savedName.current) {
          await call("admin_set_app_name", w.game_key, w.name.trim())
          savedName.current = w.name.trim()
        }
        appsChanged()
        const keyless = w.delivery === "webhook" && canKeys ? apps().filter((b) => !has("webhook_secret", b)) : []
        if (keyless.length) {
          const secret = genSecret()
          for (const scope of scopes("webhook_secret", keyless)) await saveSecret(scope, "webhook_secret", secret)
          setGenerated((g) => ({ ...g, webhook_secret: secret }))
        }
      } else if (step === 2 && canKeys) {
        // A key typed for the default account replaces the one other apps read from default.
        const replaced = keyGroups().flatMap((g) => g.account !== "default" ? [] : g.store.secrets
          .filter((spec) => spec.account_wide && (keys[keyId(g.store.id, g.account, spec.name)] || "").trim())
          .map((spec) => ({ spec, users: defaultUsers(spec.name) }))
          .filter((x) => x.users.length > 0))
        if (replaced.length && !window.confirm(
          replaced.map((x) => `${x.spec.label} in default is used by ${x.users.map((a) => `${buildLabel(a)} ${a.store_app_id}`).join(", ")}.`).join("\n") +
          "\n\nSaving replaces it for them too. For an app of another developer account, Cancel and pick a Developer account for its builds in the first step.",
        )) {
          return // the finally below ends the busy state
        }
        // Account-wide store keys go to the developer account; a build's own keys to the build.
        for (const g of keyGroups()) {
          for (const spec of g.store.secrets.filter((x) => x.need !== "optional")) {
            const value = keys[keyId(g.store.id, g.account, spec.name)] || ""
            if (spec.name.endsWith("_json") && value.trim()) {
              try { JSON.parse(value) } catch { throw new Error(`${spec.label} is not JSON`) }
            }
            if (spec.account_wide) await saveSecret(g.account, spec.name, value)
            else if (spec.name !== g.store.notify_secret) for (const b of g.builds) await saveSecret(keyOf(b), spec.name, value)
          }
        }
        // Notification URL secrets are generated per build and shown once on the last step.
        for (const b of apps()) {
          const store = storeOfBuild(b)
          const spec = store.secrets.find((x) => x.name === store.notify_secret)
          if (spec && spec.need !== "optional" && !has(spec.name, b)) {
            const secret = genSecret()
            await saveSecret(keyOf(b), spec.name, secret)
            setGenerated((g) => ({ ...g, [spec.name]: secret }))
          }
        }
      } else if (step === 3) {
        const valid = w.products.filter((p) => p.product_id.trim())
        const items = apps()
          .filter((a) => a.products)
          .flatMap((a) => valid.map((p) => ({
            app_id: keyOf(a), product_id: productIdIn(p, a.store).trim(), catalog_id: p.product_id.trim(), kind: p.kind, price_micros: p.price_micros || 0, currency: p.currency || "",
            ...(p.period && p.kind === "subscription" ? { period: p.period } : {}),
            ...(p.title ? { title: p.title } : {}), ...(p.description ? { description: p.description } : {}),
          })))
        if (items.length) {
          onChange()
          await call("admin_upsert_products", JSON.stringify(items))
        }
        void runChecks()
      }
      setStep((x) => x + 1)
    } catch (e) {
      toast.error(errorText(e))
    } finally {
      setBusy(false)
    }
  }

  const createIdentity = async () => {
    let origin = ""
    try { origin = new URL(w.spacetime_url).origin } catch { /* invalid URL */ }
    if (origin !== location.origin) {
      setIdHint(<>This page can only call its own server. Run <code>curl -X POST {w.spacetime_url}/v1/identity</code> and paste the <code>token</code> above.</>)
      return
    }
    try {
      const r = await newIdentity()
      setToken(r.token)
      set("identity", r.identity)
      setIdHint(`Created ${String(r.identity).slice(0, 16)}…, saved with the next step.`)
    } catch (e) {
      toast.error(errorText(e))
    }
  }

  const updateProduct = (i: number, patch: Partial<PickedProduct>) =>
    setW((s) => ({ ...s, products: s.products.map((p, j) => (j === i ? { ...p, ...patch } : p)) }))

  /** Builds whose store catalog can be imported (Google Play, App Store). */
  const importers = apps().filter((b) => storeOfBuild(b).product_import)
  const loadCatalog = async (importer: Build) => {
    setCatalog([])
    try {
      const r = await proc<{ products: CatalogRow[] }>("admin_list_store_products", keyOf(importer))
      setCatalog(r.products)
    } catch (e) {
      setCatalog(null)
      toast.error(errorText(e))
    }
  }

  const takeCatalog = () => {
    setW((s) => {
      const products = [...s.products]
      for (const p of catalogPick) {
        const i = products.findIndex((x) => x.product_id === p.product_id)
        if (i >= 0) products[i] = { ...products[i], ...p }
        else products.push(p)
      }
      return { ...s, products }
    })
    setCatalog(null)
  }

  const unityConfig = reports ? toUnityConfig(reports.base, apps(), w.products) : ""

  /** A pasted Unity config: builds merged by store and app id, products by id (keeping prices). */
  const applyUnity = (c: ParsedUnityConfig) => {
    setW((s) => {
      let builds = [...s.builds]
      for (const u of c.builds) {
        if (builds.some((b) => b.store === u.store && b.store_app_id === u.store_app_id)) continue
        const empty = builds.findIndex((b) => !b.store_app_id.trim() && b.store === u.store)
        if (empty >= 0) builds[empty] = { ...builds[empty], store_app_id: u.store_app_id }
        else builds.push({ ...newBuild(u.platform), store: u.store, store_app_id: u.store_app_id })
      }
      if (c.builds.length) builds = builds.filter((b) => b.store_app_id.trim())
      const products = [...s.products]
      for (const u of c.products) {
        const i = products.findIndex((p) => p.product_id === u.product_id)
        // A price already entered here wins; the Unity fallback price fills the gaps.
        const priced = (p: PickedProduct) => (p.price_micros ? p : { ...p, price_micros: u.price_micros, currency: u.currency })
        const period = u.period ? { period: u.period } : {}
        if (i >= 0) products[i] = priced({ ...period, ...products[i], kind: u.kind, store_ids: u.store_ids })
        else products.push({ product_id: u.product_id, kind: u.kind, store_ids: u.store_ids, price_micros: u.price_micros, currency: u.currency, ...period })
      }
      const game_key = s.game_key || suggestGameKey(builds.map((b) => b.store_app_id))
      return { ...s, builds, products, game_key }
    })
    toast.success(`Pasted ${c.builds.length} build(s) and ${c.products.length} product(s)`)
  }

  return (
    <>
      <DialogHeader>
        <DialogTitle>{existing ? `Set up ${existing.name}` : "Add an app"}</DialogTitle>
        <DialogDescription>An app is one product with any number of builds: Google Play, App Store, Amazon Appstore, ... Every step saves what it collected, so the wizard can be run again.</DialogDescription>
      </DialogHeader>
      <ol className="flex flex-wrap gap-x-4 gap-y-2 text-sm">
        {STEPS.map((s, i) => (
          <li key={s} className={cn("flex items-center gap-2", i === step ? "font-medium" : "text-muted-foreground")}>
            <span className={cn("flex size-6 shrink-0 items-center justify-center rounded-full border text-xs",
              i < step && "border-primary bg-primary text-primary-foreground", i === step && "border-primary text-primary")}>
              {i < step ? <CheckIcon className="size-3.5" /> : i + 1}
            </span>
            {s}
          </li>
        ))}
      </ol>
      <Separator />
      <DialogBody>
        <div className="space-y-4 pb-1">
          {step === 0 && (
            <>
              <div className="grid items-start gap-4 sm:grid-cols-2">
                <Field label="Name" hint="How the admin page shows the app.">
                  <Input value={w.name} autoFocus={!existing} placeholder="My Game"
                    onChange={(e) => {
                      const name = e.target.value
                      setW((s) => ({ ...s, name, game_key: keyTyped ? s.game_key : gameKeyOf(name) }))
                    }} />
                </Field>
                <Field label="App key" hint={existing ? "Player tokens and server keys name it: it cannot change." : "Shared by all its builds (entitlements are per app); player tokens and server keys name it. Empty: from the app id."}>
                  <Input value={w.game_key} placeholder="my-game" readOnly={!!existing} className="font-mono"
                    onChange={(e) => {
                      set("game_key", e.target.value)
                      // Cleared: it follows the name again.
                      setKeyTyped(e.target.value !== "")
                    }} />
                </Field>
              </div>
              <div className="space-y-3">
                {w.builds.map((b, i) => {
                  const choices = storesFor(b.platform)
                  const store = storeOfBuild(b)
                  return (
                    <div key={i} className="grid gap-3 rounded-lg border p-3 sm:grid-cols-[10rem_1fr_12rem_auto] sm:items-end">
                      <Field label="Platform">
                        <Select value={b.platform} onValueChange={(v) => setBuild(i, { platform: v as Platform, store: storesFor(v)[0]?.id || "" })}>
                          <SelectTrigger className="w-full"><SelectValue /></SelectTrigger>
                          <SelectContent>{usablePlatforms().map((p) => <SelectItem key={p.id} value={p.id}>{p.name}</SelectItem>)}</SelectContent>
                        </Select>
                        {choices.length > 1 && (
                          <Select value={b.store} onValueChange={(v) => setBuild(i, { store: v })}>
                            <SelectTrigger className="w-full"><SelectValue placeholder="Store" /></SelectTrigger>
                            <SelectContent>{choices.map((c) => <SelectItem key={c.id} value={c.id}>{c.name}</SelectItem>)}</SelectContent>
                          </Select>
                        )}
                      </Field>
                      <Field label={`${store.name}: ${store.store_app_id_label}`}>
                        <Input value={b.store_app_id} onChange={(e) => setBuild(i, { store_app_id: e.target.value.trim() })} placeholder={store.store_app_id_placeholder} />
                      </Field>
                      <Field label="Developer account">
                        <AccountSelect value={b.account} accounts={allAccounts} onChange={(v) => setBuild(i, { account: v })} />
                      </Field>
                      <Button variant="ghost" size="icon" aria-label="Remove build"
                        onClick={() => setW((s) => ({ ...s, builds: s.builds.filter((_, j) => j !== i) }))}>
                        <Trash2Icon />
                      </Button>
                    </div>
                  )
                })}
              </div>
              <div className="flex flex-wrap gap-2">
                <Button variant="outline" size="sm" onClick={() => setW((s) => ({ ...s, builds: [...s.builds, newBuild("android", s.builds[0]?.account)] }))}>
                  <PlusIcon /> Add a build
                </Button>
                <UnityPaste onApply={applyUnity} />
              </div>
              <p className="text-sm text-muted-foreground">
                Empty rows are skipped. Store keys are saved for the developer account, so the next app from the same account reuses them.
                Builds of different stores may share an app id: a game on Google Play, the App Store and the Amazon Appstore is three builds of one package name.
              </p>
            </>
          )}

          {step === 1 && (
            <>
              <DeliveryFields value={w} onChange={(patch) => setW((x) => ({ ...x, ...patch }))} />
              {w.delivery === "spacetimedb" && (
                <>
                  {canKeys ? (
                    <>
                      <SecretInput label="Billing token (the identity the app database trusts)" value={token} onChange={setToken}
                        isSet={apps().length > 0 && apps().every((b) => has("spacetime_token", b))} hint={idHint} />
                      <Button variant="outline" size="sm" onClick={createIdentity}><PlusIcon /> Create billing identity</Button>
                    </>
                  ) : (
                    <KeysByAdmin what="The billing token (spacetime_token)" />
                  )}
                  <pre className="overflow-x-auto rounded-md bg-muted p-3 font-mono text-xs">{reducerSnippet(w.identity)}</pre>
                </>
              )}
              {w.delivery === "webhook" && (canKeys ? (
                <p className="text-sm text-muted-foreground">
                  A new HMAC key is generated and shown on the last step unless one is already set. Verify <code>X-Billing-Signature</code> and answer 2xx to unknown events.
                </p>
              ) : (
                <KeysByAdmin what="The webhook's HMAC key (webhook_secret)" />
              ))}
              {w.delivery === "none" && (
                <p className="text-sm text-muted-foreground">The server verifies purchases and keeps entitlements; the app grants rewards on <code>PurchaseSucceeded</code>.</p>
              )}
            </>
          )}

          {step === 2 && !canKeys && (
            <>
              <KeysByAdmin what="Store keys" />
              <ul className="space-y-1 text-sm">
                {keyGroups().map((g) => {
                  const specs = g.store.secrets.filter((x) => x.need !== "optional" && x.name !== g.store.notify_secret)
                  const missing = specs.filter((spec) => sourceOf(spec.name, g.account, g.builds) !== "own")
                  return (
                    <li key={`${g.store.id}|${g.account}`}>
                      <span className="font-medium">{g.store.name}</span>
                      {g.account !== "default" && <span className="text-muted-foreground"> · account {g.account}</span>}
                      {": "}
                      {!specs.length ? <span className="text-muted-foreground">no keys needed</span>
                        : !missing.length ? <span className="text-muted-foreground">set</span>
                        : <span className="text-muted-foreground">{missing.map((s) => s.label).join(", ")}</span>}
                    </li>
                  )
                })}
              </ul>
              {keyGroups().some((g) => g.store.notify_secret) && (
                <p className="text-xs text-muted-foreground">An admin also generates the secret of the notification URL (the build's Setup tab).</p>
              )}
            </>
          )}
          {step === 2 && canKeys && (
            <>
              {keyGroups().map((g) => {
                const specs = g.store.secrets.filter((x) => x.need !== "optional" && x.name !== g.store.notify_secret)
                return (
                  <div key={`${g.store.id}|${g.account}`} className="space-y-3">
                    <h3 className="text-sm font-medium">
                      {g.store.name}{g.account !== "default" && <span className="font-normal text-muted-foreground"> · account {g.account}</span>}
                    </h3>
                    {specs.map((spec) => {
                      const value = keys[keyId(g.store.id, g.account, spec.name)] || ""
                      const users = g.account === "default" && spec.account_wide && value.trim() ? defaultUsers(spec.name) : []
                      return (
                        <SecretInput key={spec.name} label={spec.label} file={spec.file} value={value}
                          onChange={(v) => setKeys((k) => ({ ...k, [keyId(g.store.id, g.account, spec.name)]: v }))}
                          isSet={sourceOf(spec.name, g.account, g.builds)}
                          hint={users.length > 0 && (
                            <span className="text-amber-600 dark:text-amber-400">
                              Replaces the default key of {users.map((a) => `${buildLabel(a)} ${a.store_app_id}`).join(", ")}. For an app of another
                              developer account, go Back and pick its Developer account instead.
                            </span>
                          )} />
                      )
                    })}
                    <p className="text-xs text-muted-foreground">
                      Where to get {specs.length > 1 ? "these" : "it"}: docs/store-setup.md, {g.store.name}.
                      {g.store.notify_secret && " The secret of the notification URL is generated for you."}
                    </p>
                  </div>
                )
              })}
              {!keyGroups().length && <p className="text-sm text-muted-foreground">No store keys needed.</p>}
            </>
          )}

          {step === 3 && (
            <>
              <p className="text-sm text-muted-foreground">Store product ids. Prices are used for revenue when the store does not report one (Google Play, Amazon).</p>
              <div className="space-y-2">
                {w.products.map((p, i) => (
                  <div key={i} className="grid grid-cols-[1fr_10rem_6rem_5rem_auto] items-center gap-x-2 gap-y-1">
                    <Input className="font-mono text-xs" placeholder="product_id" value={p.product_id} onChange={(e) => updateProduct(i, { product_id: e.target.value })} />
                    <Select value={p.kind} onValueChange={(v) => updateProduct(i, { kind: v as Kind })}>
                      <SelectTrigger className="w-full"><SelectValue /></SelectTrigger>
                      <SelectContent>{KINDS.map((k) => <SelectItem key={k} value={k}>{k}</SelectItem>)}</SelectContent>
                    </Select>
                    <Input type="number" step="0.01" min="0" placeholder="price" value={p.price_micros ? p.price_micros / 1e6 : ""}
                      onChange={(e) => updateProduct(i, { price_micros: Math.round(Number(e.target.value || 0) * 1e6) })} />
                    <Input placeholder="USD" value={p.currency} onChange={(e) => updateProduct(i, { currency: e.target.value.toUpperCase() })} />
                    <Button variant="ghost" size="icon" aria-label="Remove" onClick={() => setW((s) => ({ ...s, products: s.products.filter((_, j) => j !== i) }))}>
                      <Trash2Icon />
                    </Button>
                    {Object.keys(p.store_ids || {}).length > 0 && (
                      <p className="col-span-full truncate px-1 font-mono text-xs text-muted-foreground">
                        {Object.entries(p.store_ids!).map(([store, id]) => `${storeById(store)?.name || store}: ${id}`).join(" · ")}
                      </p>
                    )}
                  </div>
                ))}
                {!w.products.length && (
                  <p className="rounded-md border border-dashed py-6 text-center text-sm text-muted-foreground">No products yet: add them by hand or import them from a store.</p>
                )}
              </div>
              <div className="flex flex-wrap items-center gap-2">
                <Button variant="outline" size="sm" onClick={() => set("products", [...w.products, { product_id: "", kind: "consumable", price_micros: 0, currency: "USD" }])}>
                  <PlusIcon /> Add product
                </Button>
                {importers.map((b) => (
                  <Button key={keyOf(b)} variant="outline" size="sm" onClick={() => loadCatalog(b)}><DownloadIcon /> Import from {storeOfBuild(b).name}</Button>
                ))}
              </div>
              <p className="text-xs text-muted-foreground">
                Later, the app's <span className="font-medium text-foreground">Products</span> tab also syncs with the stores, exports the catalog and creates
                products in Google Play and the App Store.
              </p>
              {apps().length > 1 && (
                <div className="space-y-2 rounded-md border bg-muted/30 p-3">
                  <p className="text-xs text-muted-foreground">Save these products for the builds</p>
                  <div className="flex flex-wrap gap-x-6 gap-y-2">
                    {w.builds.map((b, i) => b.store_app_id && (
                      <div key={keyOf(b)} className="flex items-center gap-2">
                        <Checkbox id={`to-${i}`} checked={b.products} onCheckedChange={(v) => setBuild(i, { products: v === true })} />
                        <Label htmlFor={`to-${i}`} className="font-normal">{buildLabel(b)}</Label>
                      </div>
                    ))}
                  </div>
                </div>
              )}
              {catalog && (
                <div className="space-y-3 rounded-lg border p-3">
                  {catalog.length ? <CatalogPicker rows={catalog} onChange={onCatalogPick} /> : <Loading rows={3} />}
                  <div className="flex justify-end"><Button size="sm" onClick={takeCatalog} disabled={!catalogPick.length}>Add selected</Button></div>
                </div>
              )}
            </>
          )}

          {step === 4 && (
            !reports ? (
              <div className="space-y-3"><p className="text-sm text-muted-foreground">Checking… (up to 10 seconds per app)</p><Loading rows={5} /></div>
            ) : (
              <div className="space-y-6">
                {reports.reports.map((r) => <ReportView key={r.app_id} report={r} />)}
                <Separator />
                <div className="space-y-3">
                  <h3 className="text-sm font-medium">Copy into the stores and the game</h3>
                  {reports.reports.map((r) => {
                    const u = reportUrls(r, reports.base, generated)
                    const b = apps().find((x) => keyOf(x) === r.app_id)
                    const name = b ? buildLabel(b) : r.app_id
                    return u.notify && (
                      <Fragment key={r.app_id}>
                        <CopyField label={`${name}: ${u.notifyLabel}`} value={u.notify} />
                        {u.pushAudience && (
                          <div className="grid gap-3 sm:grid-cols-2">
                            <CopyField label={`${name}: push authentication, service account`} value={u.pushAccount || "the client_email of google_service_account_json"} />
                            <CopyField label={`${name}: push authentication, audience`} value={u.pushAudience} />
                          </div>
                        )}
                      </Fragment>
                    )
                  })}
                  <CopyField label="Webhook HMAC key (shown once)" value={generated.webhook_secret || ""} />
                  <CopyField label="Unity config: paste it into the Purser config inspector" value={unityConfig} />
                  {Object.keys(generated).some((k) => k !== "webhook_secret") && <p className="text-xs text-muted-foreground">Notification URLs with a new secret are shown only now; the secret is stored on the server.</p>}
                </div>
              </div>
            )
          )}
        </div>
      </DialogBody>
      <DialogFooter className="gap-2">
        {step > 0 && step < 4 && <Button variant="outline" onClick={() => setStep((s) => s - 1)} disabled={busy}>Back</Button>}
        {step < 4 ? (
          <Button onClick={next} disabled={busy}>{step === 3 ? "Save and check" : "Save and continue"}</Button>
        ) : (
          <>
            {hasAppleBuild && (
              <Button variant="outline" onClick={() => runChecks(w, true)} disabled={!reports}
                title="Asks Apple to send a TEST notification to this server; the next check shows whether it arrived">
                Apple test notification
              </Button>
            )}
            <Button variant="outline" onClick={() => runChecks()} disabled={!reports}>Check again</Button>
            <Button onClick={() => onClose(w.game_key)}>Done</Button>
          </>
        )}
      </DialogFooter>
    </>
  )
}

/** "Paste from Unity": the config the Unity inspector copies (builds and products). */
function UnityPaste({ onApply }: { onApply: (c: ParsedUnityConfig) => void }) {
  const [open, setOpen] = useState(false)
  const [text, setText] = useState("")
  const [error, setError] = useState<string | null>(null)
  const apply = () => {
    try {
      onApply(parseUnityConfig(text))
      setOpen(false)
      setText("")
      setError(null)
    } catch (e) {
      setError(errorText(e))
    }
  }
  return (
    <Dialog open={open} onOpenChange={(o) => { setOpen(o); if (!o) setError(null) }}>
      <Button variant="outline" size="sm" onClick={() => setOpen(true)}><ClipboardPasteIcon /> Paste from Unity</Button>
      <DialogContent className="sm:max-w-2xl">
        <DialogHeader>
          <DialogTitle>Paste from Unity</DialogTitle>
          <DialogDescription>
            The JSON the Purser config inspector copies. It fills in the builds (on the default developer account) and the products;
            prices can be set in the Products step.
          </DialogDescription>
        </DialogHeader>
        <Textarea className="min-h-56 font-mono text-xs" value={text} onChange={(e) => { setText(e.target.value); setError(null) }} spellCheck={false}
          placeholder={'{"serverBaseUrl": "...", "builds": [{"store": "google", "appId": "com.example.mygame"}], "products": [...]}'} />
        {error && <ErrorBox error={error} />}
        <DialogFooter><Button onClick={apply} disabled={!text.trim()}>Fill in</Button></DialogFooter>
      </DialogContent>
    </Dialog>
  )
}

/** A step's keys are left to an admin: the signed-in role cannot set keys. */
function KeysByAdmin({ what }: { what: string }) {
  return (
    <p className="rounded-md border border-dashed p-3 text-sm text-muted-foreground">
      {what}: an admin adds them on the app's Keys tab. Your role sets up the app without keys; the last step shows what is still missing.
    </p>
  )
}
