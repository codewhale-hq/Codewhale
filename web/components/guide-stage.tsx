"use client";

import { useEffect, useRef, useState } from "react";
import { DotWhale } from "@/components/dot-whale";
import { HoldStill } from "@/components/hold-still";
import { type GuideForm, STEPS, type StepForm } from "@/lib/living/forms";
import { isHeld } from "@/lib/living/hold";

export type GuideTopic = GuideForm | "mode";

export interface GuideStageText {
  hold: string;
  steps: Record<StepForm, string>;
}

const STEP_MS = 2900;
const isStep = (form: string): form is StepForm => (STEPS as readonly string[]).includes(form);

export function GuideStage({ first, text }: { first: GuideTopic; text: GuideStageText }) {
  const [topic, setTopic] = useState<GuideTopic>(first);
  const [step, setStep] = useState<StepForm>(STEPS[1]);
  const stage = useRef<HTMLDivElement>(null);

  useEffect(() => {
    const guide = stage.current?.parentElement;
    if (!guide) return;
    const sections = Array.from(guide.querySelectorAll<HTMLElement>("[data-guide]"));
    const inside = new Set<Element>();
    let shown: HTMLElement | undefined;
    const watcher = new IntersectionObserver(
      (entries) => {
        for (const { target, isIntersecting } of entries) {
          if (isIntersecting) inside.add(target);
          else inside.delete(target);
        }
        const met = sections.filter((section) => inside.has(section)).at(-1);
        if (!met || met === shown) return;
        shown = met;
        setTopic(met.dataset.guide as GuideTopic);
        setStep(STEPS[1]);
      },
      { rootMargin: "-48% 0px -48% 0px" },
    );
    for (const section of sections) watcher.observe(section);
    return () => watcher.disconnect();
  }, []);

  useEffect(() => {
    if (topic !== "mode") return;
    let index = 1;
    const reduced = window.matchMedia("(prefers-reduced-motion: reduce)");
    const timer = window.setInterval(() => {
      if (reduced.matches || isHeld()) return;
      index += 1;
      setStep(STEPS[index % STEPS.length]);
      if (index === STEPS.length) window.clearInterval(timer);
    }, STEP_MS);
    return () => window.clearInterval(timer);
  }, [topic]);

  const form = topic === "mode" ? step : topic;
  const caption = isStep(form) ? text.steps[form] : null;

  return (
    <div ref={stage} className="guide-stage">
      <div className="guide-perch" data-perch={first === "mode" ? "reading" : first} data-form={form}>
        <DotWhale />
      </div>
      <p className="guide-caption" aria-hidden="true">{caption}</p>
      <HoldStill label={text.hold} />
    </div>
  );
}
