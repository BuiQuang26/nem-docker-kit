import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { useEffect, useId, useRef, useState } from "react";
import { useTranslation } from "react-i18next";

import { api } from "../api/client";
import type { CommandError, ContainerRun, PortPublish, RestartPolicy, RunMount, RunResult, ServerId } from "../api/types";
import { isValidImageRef, registryOf, withDefaultTag } from "../lib/images";
import { ACTIVE_STATES } from "../lib/networks";
import {
  isCleanPath,
  isValidContainerName,
  parseCpus,
  parseEnv,
  parseHostPort,
  parseMemory,
  parsePort,
  splitCommand,
} from "../lib/run";
import { isValidVolumeName, parseKeyValues } from "../lib/volumes";
import { Icon } from "./Icon";
import { ModalDialog } from "./Modal";
import { RegistryDialog } from "./RegistryDialog";
import { Select } from "./Select";

export const RUN_KEY = "runContainer";

interface PortRow {
  key: number;
  host: string;
  container: string;
  protocol: PortPublish["protocol"];
}
interface MountRow extends RunMount {
  key: number;
}

// Same rule as `is_valid_exec_user` in nem-core.
const USER = /^[A-Za-z0-9_.-]{1,64}(:[A-Za-z0-9_.-]{1,64})?$/;
const RESTART: RestartPolicy[] = ["no", "unless-stopped", "always", "on-failure"];
const PROTOCOLS = ["tcp", "udp", "sctp"] as const;
const SHELLS = /^(?:.*\/)?(?:ba|a|da|z)?sh$/;

let rowSeq = 0;
const newKey = () => ++rowSeq;

function FieldError({ text }: { text: string | null }) {
  return text ? (
    <span className="field-error" role="alert">
      {text}
    </span>
  ) : null;
}

interface Props {
  serverId: ServerId;
  serverName: string;
  production: boolean;
  initialImage: string;
  /** Put away while it works: a banner stands in for the dialog. */
  hidden: boolean;
  onHide: () => void;
  onShow: () => void;
  onClose: () => void;
  onOpenContainer: (result: RunResult) => void;
}

/**
 * The `docker run` form. A pull can take minutes, so the dialog can be put
 * away meanwhile; the form stays filled in, to be fixed after an error.
 */
export function RunContainer({
  serverId,
  serverName,
  production,
  initialImage,
  hidden,
  onHide,
  onShow,
  onClose,
  onOpenContainer,
}: Props) {
  const { t } = useTranslation();
  const uid = useId();
  const queryClient = useQueryClient();
  const [image, setImage] = useState(initialImage);
  const [name, setName] = useState("");
  const [ports, setPorts] = useState<PortRow[]>([]);
  const [mounts, setMounts] = useState<MountRow[]>([]);
  const [env, setEnv] = useState("");
  const [network, setNetwork] = useState("bridge");
  const [restart, setRestart] = useState<RestartPolicy>("no");
  const [interactive, setInteractive] = useState(false);
  const [autoRemove, setAutoRemove] = useState(false);
  const [pull, setPull] = useState(false);
  const [command, setCommand] = useState("");
  const [entrypoint, setEntrypoint] = useState("");
  const [memory, setMemory] = useState("");
  const [cpus, setCpus] = useState("");
  const [user, setUser] = useState("");
  const [workingDir, setWorkingDir] = useState("");
  const [labels, setLabels] = useState("");
  /** Registry to log in to, after it refused the image. */
  const [loginTo, setLoginTo] = useState<string | null>(null);

  const images = useQuery({ queryKey: ["images", serverId], queryFn: () => api.listImages(serverId), enabled: !hidden });
  const groups = useQuery({
    queryKey: ["containers", serverId],
    queryFn: () => api.listContainerGroups(serverId),
    enabled: !hidden,
  });
  const networks = useQuery({
    queryKey: ["networks", serverId],
    queryFn: () => api.listNetworks(serverId),
    enabled: !hidden,
  });
  const volumes = useQuery({
    queryKey: ["volumes", serverId],
    queryFn: () => api.listVolumes(serverId),
    // Only for the suggestions of a volume row.
    enabled: !hidden && mounts.length > 0,
  });
  const containers = groups.data?.flatMap((g) => g.containers) ?? [];

  const ref = image.trim();
  const imageOk = isValidImageRef(ref);
  const local = imageOk
    ? images.data?.find((i) => i.id === ref || i.tags.includes(withDefaultTag(ref)))
    : undefined;
  // An id names a local image: it cannot be pulled.
  const byId = ref.startsWith("sha256:");
  const willPull = !byId && (pull || !local);
  const detail = useQuery({
    queryKey: ["image", serverId, local?.id],
    queryFn: () => api.inspectImage(serverId, local!.id),
    enabled: !hidden && local != null,
  }).data;

  const hiddenRef = useRef(hidden);
  hiddenRef.current = hidden;
  const run = useMutation({
    mutationKey: [RUN_KEY],
    // The variables may hold secrets: forgotten with the form.
    gcTime: 0,
    mutationFn: (spec: ContainerRun) => api.runContainer(serverId, spec),
    onSuccess: (result, spec) => {
      if (hiddenRef.current) return;
      // A `--rm` container may be gone already: nothing to open.
      if (!spec.autoRemove) onOpenContainer(result);
      if (spec.autoRemove || result.warnings.length > 0) onHide();
      else onClose();
    },
    onSettled: () => {
      for (const key of ["containers", "images", "image", "diskUsage", "overview", "events", "volumes", "volumeUsage", "networks", "network"]) {
        void queryClient.invalidateQueries({ queryKey: [key, serverId] });
      }
      void queryClient.invalidateQueries({ queryKey: ["servers"] });
    },
  });
  const pending = run.isPending;
  const error = run.error as unknown as CommandError | null;
  const errorRef = useRef<HTMLParagraphElement>(null);
  useEffect(() => {
    if (error && !hidden) errorRef.current?.scrollIntoView({ block: "nearest" });
  }, [error, hidden]);

  if (hidden) {
    const done = run.data;
    const label = run.variables?.name ?? run.variables?.image ?? ref;
    return (
      <div className="banners run-banners">
        <div
          className={`banner ${error ? "banner-danger" : !done ? "banner-info" : done.warnings.length ? "banner-warn" : "banner-ok"}`}
          role={error ? "alert" : "status"}
        >
          <span>
            {error
              ? t("run.failedOn", { name: label, server: serverName, message: error.message })
              : done
                ? [t("run.done", { name: done.name, server: serverName }), ...done.warnings].join(" ")
                : t("run.runningOn", { name: label, server: serverName })}
          </span>
          {error || pending ? (
            <button type="button" className="btn btn-banner" onClick={onShow}>
              {error ? t("run.fix") : t("run.show")}
            </button>
          ) : (
            done &&
            !run.variables?.autoRemove && (
              <button
                type="button"
                className="btn btn-banner"
                onClick={() => {
                  onOpenContainer(done);
                  onClose();
                }}
              >
                {t("actions.details")}
              </button>
            )
          )}
          {!pending && (
            <button type="button" className="btn btn-banner run-dismiss" onClick={onClose}>
              {t("actions.dismiss")}
            </button>
          )}
        </div>
      </div>
    );
  }

  const n = name.trim();
  const nameError = !n
    ? null
    : !isValidContainerName(n)
      ? t("run.nameInvalid")
      : containers.some((c) => c.name === n)
        ? t("run.nameTaken")
        : null;

  const onHost = network === "host";
  const portRows = ports
    .filter((r) => r.host.trim() || r.container.trim())
    .map((r) => ({ row: r, host: parseHostPort(r.host.trim()), container: parsePort(r.container.trim()) }));
  const badPort = portRows.find((p) => !p.host || !p.container)?.row.key;
  const specPorts: PortPublish[] = portRows.flatMap(({ row, host, container }) =>
    host && container ? [{ ...host, containerPort: container, protocol: row.protocol }] : [],
  );
  // A warning only: two addresses of the host may share a port.
  const clashes = new Set(specPorts.flatMap((p) => {
    const other =
      p.hostPort != null &&
      containers.find(
        (c) =>
          ACTIVE_STATES.has(c.state) &&
          c.ports.some((x) => x.publicPort === p.hostPort && x.protocol === p.protocol),
      );
    return other ? [t("run.portTaken", { port: p.hostPort, name: other.name })] : [];
  }));

  const mountRows = mounts
    .map((m) => ({ ...m, source: m.source.trim(), target: m.target.trim() }))
    .filter((m) => m.source || m.target);
  const mountError = (m: MountRow): string | null => {
    if (m.kind === "volume" ? !isValidVolumeName(m.source) : !isCleanPath(m.source))
      return t(m.kind === "volume" ? "run.volumeInvalid" : "run.bindInvalid");
    if (m.target === "/" || !isCleanPath(m.target)) return t("run.targetInvalid");
    if (mountRows.some((o) => o.key !== m.key && o.target === m.target)) return t("run.targetTwice", { path: m.target });
    return null;
  };
  const badMount = mountRows.find((m) => mountError(m));

  const parsedEnv = parseEnv(env);
  const parsedLabels = parseKeyValues(labels);
  const cmd = splitCommand(command);
  const entry = splitCommand(entrypoint);
  const mem = memory.trim() ? parseMemory(memory.trim()) : undefined;
  const cpu = cpus.trim() ? parseCpus(cpus.trim()) : undefined;
  const u = user.trim();
  const dir = workingDir.trim();
  const userError = u !== "" && !USER.test(u) ? t("exec.userError") : null;
  const dirError = dir !== "" && !isCleanPath(dir) ? t("run.workingDirInvalid") : null;

  const build = (): ContainerRun | null => {
    if (!imageOk || nameError || (!onHost && badPort != null) || badMount || userError || dirError) return null;
    if (!("values" in parsedEnv) || !("values" in parsedLabels) || !cmd || !entry || mem === null || cpu === null)
      return null;
    return {
      image: ref,
      name: n || null,
      entrypoint: entry,
      command: cmd,
      env: parsedEnv.values,
      ports: onHost ? [] : specPorts,
      mounts: mountRows.map(({ kind, source, target, readOnly }) => ({ kind, source, target, readOnly })),
      network: network === "bridge" ? null : network,
      restart,
      memory: mem ?? null,
      cpus: cpu ?? null,
      user: u || null,
      workingDir: dir || null,
      labels: parsedLabels.values,
      interactive,
      autoRemove: autoRemove && restart === "no",
      pull: pull && !byId,
    };
  };
  const spec = build();

  const setPort = (key: number, patch: Partial<PortRow>) =>
    setPorts((all) => all.map((r) => (r.key === key ? { ...r, ...patch } : r)));
  const setMount = (key: number, patch: Partial<MountRow>) =>
    setMounts((all) => all.map((r) => (r.key === key ? { ...r, ...patch } : r)));

  // What the image declares and the form does not cover yet.
  const missingPorts = (detail?.exposedPorts ?? []).filter(
    (p) => !ports.some((r) => `${r.container.trim()}/${r.protocol}` === p),
  );
  const missingVolumes = (detail?.volumes ?? []).filter((v) => !mounts.some((m) => m.target.trim() === v));
  const imageCommand = detail ? [...detail.entrypoint, ...detail.cmd] : [];
  // A shell without a terminal ends at once.
  const endsAtOnce =
    !interactive && !command.trim() && !entrypoint.trim() && imageCommand.length === 1 && SHELLS.test(imageCommand[0]);

  const networkNames = (networks.data ?? []).map((x) => x.name).filter((x) => x !== "bridge");
  const text = (value: string, set: (v: string) => void, invalid = false) => ({
    className: "mono",
    value,
    onChange: (e: React.ChangeEvent<HTMLInputElement>) => set(e.target.value),
    spellCheck: false,
    autoCapitalize: "off",
    autoComplete: "off",
    "aria-invalid": invalid || undefined,
  });
  const removeButton = (label: string, onClick: () => void) => (
    <button type="button" className="btn btn-icon" aria-label={label} title={label} onClick={onClick}>
      <Icon name="close" size={14} />
    </button>
  );

  const form = (
    <ModalDialog
      title={t("run.title")}
      size="lg"
      noValidate
      headExtra={
        <>
          <span className="faint small">{serverName}</span>
          {production && <span className="tag-prod">{t("server.production")}</span>}
        </>
      }
      onClose={pending ? onHide : onClose}
      onSubmit={(e) => {
        e.preventDefault();
        if (spec && !pending) run.mutate(spec);
      }}
      footer={
        <>
          {pending && (
            <span className="faint small" role="status">
              {willPull ? t("run.pullingHint") : t("run.startingHint")}
            </span>
          )}
          <span className="spacer" />
          <button type="button" className="btn btn-lg" onClick={pending ? onHide : onClose}>
            {pending ? t("run.hide") : t("actions.cancel")}
          </button>
          <button type="submit" className="btn btn-lg btn-primary" disabled={!spec || pending}>
            {pending ? t("actions.working") : t("run.submit")}
          </button>
        </>
      }
    >
      <fieldset className="run-form" disabled={pending}>
        <div className="grid-2">
          <label className="field">
            <span>{t("run.image")}</span>
            <input
              {...text(image, setImage, ref !== "" && !imageOk)}
              list={`${uid}-images`}
              placeholder={t("images.pullPlaceholder")}
              autoFocus
            />
            <datalist id={`${uid}-images`}>
              {[...new Set((images.data ?? []).flatMap((i) => i.tags))]
                .filter((x) => !x.startsWith("<none>"))
                .map((x) => (
                  <option key={x} value={x} />
                ))}
            </datalist>
            {ref !== "" && !imageOk ? (
              <FieldError text={t("images.pullInvalid")} />
            ) : (
              imageOk && images.data && !local && !byId && <span className="faint">{t("run.willPull", { ref: withDefaultTag(ref) })}</span>
            )}
          </label>
          <label className="field">
            <span>{t("run.name")}</span>
            <input {...text(name, setName, nameError != null)} placeholder={t("run.namePlaceholder")} />
            <FieldError text={nameError} />
          </label>
        </div>

        <fieldset className="ipam">
          <legend>{t("run.ports")}</legend>
          {onHost ? (
            <p className="faint small">{t("run.portsOnHost")}</p>
          ) : (
            <>
              {ports.map((r) => (
                <div key={r.key} className="field run-row run-port">
                  <input
                    {...text(r.host, (host) => setPort(r.key, { host }), parseHostPort(r.host.trim()) == null)}
                    aria-label={t("run.hostPort")}
                    placeholder={t("run.hostPortPlaceholder")}
                  />
                  <span aria-hidden="true">→</span>
                  <input
                    {...text(
                      r.container,
                      (container) => setPort(r.key, { container }),
                      (r.container.trim() !== "" || r.host.trim() !== "") && parsePort(r.container.trim()) == null,
                    )}
                    aria-label={t("run.containerPort")}
                    placeholder={t("run.containerPortPlaceholder")}
                    inputMode="numeric"
                  />
                  <Select
                    value={r.protocol}
                    options={PROTOCOLS.map((p) => ({ value: p, label: p }))}
                    onChange={(protocol) => setPort(r.key, { protocol })}
                    aria-label={t("run.protocol")}
                    disabled={pending}
                  />
                  {removeButton(t("run.removePort"), () => setPorts((all) => all.filter((x) => x.key !== r.key)))}
                </div>
              ))}
              {badPort != null && <FieldError text={t("run.portInvalid")} />}
              {[...clashes].map((c) => (
                <span key={c} className="hint">
                  {c}
                </span>
              ))}
              <div className="run-add">
                <button
                  type="button"
                  className="btn btn-sm"
                  onClick={() => setPorts((all) => [...all, { key: newKey(), host: "", container: "", protocol: "tcp" }])}
                >
                  <Icon name="plus" size={12} />
                  {t("run.addPort")}
                </button>
                {missingPorts.map((p) => (
                  <button
                    key={p}
                    type="button"
                    className="chip"
                    title={t("run.exposedHint")}
                    onClick={() => {
                      const [port, protocol = "tcp"] = p.split("/");
                      setPorts((all) => [
                        ...all,
                        { key: newKey(), host: port, container: port, protocol: protocol as PortRow["protocol"] },
                      ]);
                    }}
                  >
                    + {p}
                  </button>
                ))}
              </div>
            </>
          )}
        </fieldset>

        <fieldset className="ipam">
          <legend>{t("run.mounts")}</legend>
          {mounts.map((m) => (
            <div key={m.key} className="field run-row run-mount">
              <Select
                value={m.kind}
                options={[
                  { value: "volume", label: "Volume" },
                  { value: "bind", label: t("run.bind") },
                ]}
                onChange={(kind) => setMount(m.key, { kind })}
                aria-label={t("run.mountKind")}
                disabled={pending}
              />
              <input
                {...text(m.source, (source) => setMount(m.key, { source }))}
                list={m.kind === "volume" ? `${uid}-volumes` : undefined}
                aria-label={t(m.kind === "volume" ? "run.volumeName" : "run.hostPath")}
                placeholder={t(m.kind === "volume" ? "run.volumeName" : "run.hostPath")}
              />
              <span aria-hidden="true">→</span>
              <input
                {...text(m.target, (target) => setMount(m.key, { target }))}
                aria-label={t("run.target")}
                placeholder={t("run.targetPlaceholder")}
              />
              <label className="check">
                <input type="checkbox" checked={m.readOnly} onChange={(e) => setMount(m.key, { readOnly: e.target.checked })} />
                {t("run.readOnly")}
              </label>
              {removeButton(t("run.removeMount"), () => setMounts((all) => all.filter((x) => x.key !== m.key)))}
            </div>
          ))}
          <datalist id={`${uid}-volumes`}>
            {(volumes.data ?? [])
              .filter((v) => !v.anonymous)
              .map((v) => (
                <option key={v.name} value={v.name} />
              ))}
          </datalist>
          {badMount && <FieldError text={mountError(badMount)} />}
          <div className="run-add">
            <button
              type="button"
              className="btn btn-sm"
              onClick={() =>
                setMounts((all) => [...all, { key: newKey(), kind: "volume", source: "", target: "", readOnly: false }])
              }
            >
              <Icon name="plus" size={12} />
              {t("run.addMount")}
            </button>
            {missingVolumes.map((v) => (
              <button
                key={v}
                type="button"
                className="chip"
                title={t("run.imageVolumeHint")}
                onClick={() =>
                  setMounts((all) => [...all, { key: newKey(), kind: "volume", source: "", target: v, readOnly: false }])
                }
              >
                + {v}
              </button>
            ))}
          </div>
        </fieldset>

        <label className="field">
          <span>{t("run.env")}</span>
          <textarea
            className="mono"
            rows={3}
            value={env}
            onChange={(e) => setEnv(e.target.value)}
            placeholder={"APP_ENV=production\nLOG_LEVEL=info"}
            spellCheck={false}
            aria-invalid={"badLine" in parsedEnv || undefined}
          />
          <FieldError text={"badLine" in parsedEnv ? t("run.envInvalid", { line: parsedEnv.badLine }) : null} />
        </label>

        <div className="grid-2">
          <div className="field">
            <span id={`${uid}-net`}>{t("run.network")}</span>
            <Select
              value={network}
              options={["bridge", ...networkNames].map((x) => ({
                value: x,
                label: x === "bridge" ? t("run.networkDefault") : x,
              }))}
              onChange={setNetwork}
              aria-labelledby={`${uid}-net`}
              disabled={pending}
            />
          </div>
          <div className="field">
            <span id={`${uid}-restart`}>{t("run.restart")}</span>
            <Select
              value={restart}
              options={RESTART.map((x) => ({ value: x, label: t(`run.restartPolicy.${x}`) }))}
              onChange={setRestart}
              aria-labelledby={`${uid}-restart`}
              disabled={pending}
            />
          </div>
        </div>

        <div className="checks-col">
          <label className="check">
            <input type="checkbox" checked={interactive} onChange={(e) => setInteractive(e.target.checked)} />
            {t("run.interactive")}
          </label>
          {endsAtOnce && <span className="hint">{t("run.endsAtOnce")}</span>}
          <label className="check">
            <input
              type="checkbox"
              checked={autoRemove && restart === "no"}
              disabled={restart !== "no"}
              onChange={(e) => setAutoRemove(e.target.checked)}
            />
            {t("run.autoRemove")}
          </label>
          <label className="check">
            <input type="checkbox" checked={pull && !byId} disabled={byId} onChange={(e) => setPull(e.target.checked)} />
            {t("run.pull")}
          </label>
        </div>

        <details className="advanced">
          <summary>{t("run.advanced")}</summary>
          <label className="field">
            <span>{t("run.command")}</span>
            <input
              {...text(command, setCommand, cmd == null)}
              placeholder={detail?.cmd.join(" ") || t("run.imageDefault")}
            />
            <FieldError text={cmd == null ? t("run.quoteOpen") : null} />
          </label>
          <label className="field">
            <span>{t("run.entrypoint")}</span>
            <input
              {...text(entrypoint, setEntrypoint, entry == null)}
              placeholder={detail?.entrypoint.join(" ") || t("run.imageDefault")}
            />
            <FieldError text={entry == null ? t("run.quoteOpen") : null} />
          </label>
          <div className="grid-2">
            <label className="field">
              <span>{t("run.memory")}</span>
              <input {...text(memory, setMemory, mem === null)} placeholder={t("run.memoryPlaceholder")} />
              <FieldError text={mem === null ? t("run.memoryInvalid") : null} />
            </label>
            <label className="field">
              <span>{t("run.cpus")}</span>
              <input {...text(cpus, setCpus, cpu === null)} placeholder={t("run.cpusPlaceholder")} />
              <FieldError text={cpu === null ? t("run.cpusInvalid") : null} />
            </label>
            <label className="field">
              <span>{t("run.user")}</span>
              <input {...text(user, setUser, userError != null)} placeholder={detail?.user || t("run.imageDefault")} />
              <FieldError text={userError} />
            </label>
            <label className="field">
              <span>{t("run.workingDir")}</span>
              <input
                {...text(workingDir, setWorkingDir, dirError != null)}
                placeholder={detail?.workingDir || t("run.imageDefault")}
              />
              <FieldError text={dirError} />
            </label>
          </div>
          <label className="field">
            <span>{t("run.labels")}</span>
            <textarea
              className="mono"
              rows={2}
              value={labels}
              onChange={(e) => setLabels(e.target.value)}
              placeholder="team=web"
              spellCheck={false}
              aria-invalid={"badLine" in parsedLabels || undefined}
            />
            <FieldError text={"badLine" in parsedLabels ? t("networks.kvInvalid", { line: parsedLabels.badLine }) : null} />
          </label>
        </details>
      </fieldset>
      {error && (
        <p ref={errorRef} className="form-error" role="alert">
          {t("run.failed", { message: error.message })}
          {error.code === "registryAuth" && (
            <>
              {" "}
              <button
                type="button"
                className="link"
                onClick={() => setLoginTo(registryOf(run.variables?.image ?? ref))}
              >
                {t("registry.login")}
              </button>
            </>
          )}
        </p>
      )}
    </ModalDialog>
  );

  return (
    <>
      {form}
      {loginTo != null && (
        <RegistryDialog
          serverId={serverId}
          initialRegistry={loginTo}
          onClose={() => setLoginTo(null)}
          onLoggedIn={() => {
            setLoginTo(null);
            if (spec) run.mutate(spec);
          }}
        />
      )}
    </>
  );
}
