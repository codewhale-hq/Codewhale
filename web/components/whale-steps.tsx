"use client";

import { useEffect, useId, useRef, useState } from "react";
import { DotWhale } from "@/components/dot-whale";
import { HoldStill } from "@/components/hold-still";
import { STEPS, type StepForm } from "@/lib/living/forms";
import { isHeld, onHold } from "@/lib/living/hold";
import { ARRIVE, LEAVE } from "@/lib/living/life";

export interface WhaleStepsText {
  label: string;
  hold: string;
  steps: Record<StepForm, string>;
}

const FIRST_STEP_MS = 1500;
const STEP_MS = 2900;

export function WhaleSteps({ text }: { text: WhaleStepsText }) {
  const [form, setForm] = useState<StepForm>("whale");
  const perch = useRef<HTMLDivElement>(null);
  const chosen = useRef(false);
  const id = useId();

  useEffect(() => {
    const element = perch.current;
    if (!element) return;
    let timer = 0;
    let shown = false;
    const stop = () => window.clearTimeout(timer);
    const play = (index: number) => {
      timer = window.setTimeout(() => {
        if (chosen.current) return;
        setForm(STEPS[index % STEPS.length]);
        if (index < STEPS.length) play(index + 1);
        else shown = true;
      }, index === 1 ? FIRST_STEP_MS : STEP_MS);
    };
    const arrive = () => {
      stop();
      if (!shown && !chosen.current) play(1);
    };
    const leave = () => {
      stop();
      if (!chosen.current && !isHeld()) setForm("whale");
    };
    element.addEventListener(ARRIVE, arrive);
    element.addEventListener(LEAVE, leave);
    const forget = onHold(stop);
    return () => {
      stop();
      forget();
      element.removeEventListener(ARRIVE, arrive);
      element.removeEventListener(LEAVE, leave);
    };
  }, []);

  return (
    <div className="whale-steps">
      <div ref={perch} className="whale-perch" data-perch="whale" data-form={form}>
        <DotWhale />
      </div>
      <div className="whale-steps-controls">
        <fieldset className="whale-steps-choice">
          <legend className="sr-only">{text.label}</legend>
          {STEPS.map((step) => (
            <label key={step}>
              <input
                type="radio"
                name={`${id}-step`}
                value={step}
                checked={form === step}
                onChange={() => {
                  chosen.current = true;
                  setForm(step);
                }}
              />
              <span>{text.steps[step]}</span>
            </label>
          ))}
        </fieldset>
        <HoldStill label={text.hold} />
      </div>
    </div>
  );
}
