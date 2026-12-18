import { useEffect, useState } from "react";
import { api, errorText, onMachine, type Harness, type LaunchOptions } from "../api";
import { field, Label } from "./form";

const OTHER = "\u0000other";

/** Which agent a new session runs — harness, model, effort and preset — with
 * nebula's own defaults picked to start with. `machine`: the linked machine
 * it starts on, whose agents and presets these are. */
export function useAgentChoice(machine?: string) {
  const [options, setOptions] = useState<LaunchOptions | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [preset, setPreset] = useState("");
  const [harnessId, setHarnessId] = useState("");
  const [model, setModel] = useState("");
  const [customModel, setCustomModel] = useState("");
  const [effort, setEffort] = useState("");

  function pickHarness(h: Harness | undefined, m?: string | null, e?: string | null) {
    if (!h) return;
    setHarnessId(h.id);
    const wanted = m ?? h.default_model ?? "";
    setModel(wanted && !h.models.includes(wanted) ? OTHER : wanted);
    setCustomModel(wanted && !h.models.includes(wanted) ? wanted : "");
    setEffort(e ?? h.default_effort ?? "");
  }

  useEffect(() => {
    let current = true;
    setError(null);
    api<LaunchOptions>(`/api/launch${onMachine(machine)}`).then(
      (o) => {
        if (!current) return;
        setOptions(o);
        // Another machine has its own presets.
        setPreset((p) => (o.presets.some((x) => x.name === p) ? p : ""));
        pickHarness(o.harnesses.find((h) => h.id === o.default_harness) ?? o.harnesses[0]);
      },
      (e) => current && setError(errorText(e)),
    );
    return () => {
      current = false;
    };
  }, [machine]);

  const harness = options?.harnesses.find((h) => h.id === harnessId);
  const chosenPreset = options?.presets.find((p) => p.name === preset);
  const chosenModel = (model === OTHER ? customModel : model) || null;
  return {
    options,
    error,
    harness,
    preset: chosenPreset,
    /** What a launch request carries. */
    request: { harness: harnessId, model: chosenModel, effort: effort || null, preset: preset || null },
    /** One line, for a folded picker. */
    summary: [harness?.label, chosenModel ?? "default model", effort, chosenPreset?.name].filter(Boolean).join(" · "),
    fields: { preset, harnessId, model, customModel, effort, setModel, setCustomModel, setEffort, pickHarness, setPreset },
  };
}

export type AgentChoice = ReturnType<typeof useAgentChoice>;

/** Preset, agent, model and effort pickers. */
export function AgentFields({ choice }: { choice: AgentChoice }) {
  const { options, harness } = choice;
  const f = choice.fields;
  const applyPreset = (name: string) => {
    f.setPreset(name);
    const p = options?.presets.find((x) => x.name === name);
    if (p) f.pickHarness(options?.harnesses.find((h) => h.id === p.harness), p.model, p.effort);
  };
  return (
    <>
      {options && options.presets.length > 0 && (
        <Label title="Preset">
          <select className={field} value={f.preset} onChange={(e) => applyPreset(e.target.value)}>
            <option value="">None</option>
            {options.presets.map((p) => (
              <option key={p.name} value={p.name}>
                {p.name}
              </option>
            ))}
          </select>
        </Label>
      )}

      <div className="grid grid-cols-2 gap-3">
        <Label title="Agent">
          <select className={field} value={f.harnessId} onChange={(e) => f.pickHarness(options?.harnesses.find((h) => h.id === e.target.value))}>
            {options?.harnesses.map((h) => (
              <option key={h.id} value={h.id}>
                {h.label}
              </option>
            ))}
          </select>
        </Label>
        <Label title="Model">
          <select className={field} value={f.model} onChange={(e) => f.setModel(e.target.value)}>
            <option value="">Default</option>
            {harness?.models.map((m) => (
              <option key={m} value={m}>
                {m}
              </option>
            ))}
            <option value={OTHER}>Other…</option>
          </select>
        </Label>
        {f.model === OTHER && (
          <input
            className={`${field} col-span-2 font-mono`}
            value={f.customModel}
            onChange={(e) => f.setCustomModel(e.target.value)}
            placeholder="model id"
            autoCapitalize="off"
            autoCorrect="off"
          />
        )}
        {harness && harness.efforts.length > 0 && (
          <Label title="Effort">
            <select className={field} value={f.effort} onChange={(e) => f.setEffort(e.target.value)}>
              <option value="">Default</option>
              {harness.efforts.map((x) => (
                <option key={x} value={x}>
                  {x}
                </option>
              ))}
            </select>
          </Label>
        )}
      </div>
    </>
  );
}
