import { VRMHumanBoneName, VRMLoaderPlugin, VRMUtils, type VRM } from "@pixiv/three-vrm";
import * as THREE from "three";
import { GLTFLoader } from "three/addons/loaders/GLTFLoader.js";
import type { Mood } from "./avatar";

/** Shows a VRM character that breathes, blinks, looks around and speaks. Returns a function that removes it. */
export async function show(box: HTMLElement, url: string, mood: () => Mood, level: () => number): Promise<() => void> {
  const renderer = new THREE.WebGLRenderer({ alpha: true, antialias: true });
  renderer.setPixelRatio(Math.min(devicePixelRatio, 2));
  const scene = new THREE.Scene();
  const camera = new THREE.PerspectiveCamera(24, 1, 0.1, 20);
  const sun = new THREE.DirectionalLight(0xffffff, 2.4);
  sun.position.set(0.6, 1.4, 1.6);
  scene.add(sun, new THREE.AmbientLight(0xffffff, 1.1));

  const loader = new GLTFLoader();
  loader.register((parser) => new VRMLoaderPlugin(parser));
  const gltf = await loader.loadAsync(url);
  const vrm = gltf.userData.vrm as VRM;
  if (!vrm) throw new Error("not a VRM model");
  VRMUtils.removeUnnecessaryVertices(gltf.scene);
  VRMUtils.combineSkeletons(gltf.scene);
  // Older models face the other way.
  VRMUtils.rotateVRM0(vrm);
  scene.add(vrm.scene);
  box.append(renderer.domElement);

  const bone = (name: VRMHumanBoneName) => vrm.humanoid.getNormalizedBoneNode(name);
  const [head, neck, chest, spine] = [VRMHumanBoneName.Head, VRMHumanBoneName.Neck, VRMHumanBoneName.Chest, VRMHumanBoneName.Spine].map(bone);
  // From the T-pose to arms at rest.
  bone(VRMHumanBoneName.LeftUpperArm)?.rotation.set(0, 0, -1.25);
  bone(VRMHumanBoneName.RightUpperArm)?.rotation.set(0, 0, 1.25);
  bone(VRMHumanBoneName.LeftLowerArm)?.rotation.set(0, -0.25, -0.1);
  bone(VRMHumanBoneName.RightLowerArm)?.rotation.set(0, 0.25, 0.1);
  vrm.update(0);

  // Frame head and shoulders, whatever the character's height.
  const at = new THREE.Vector3();
  head?.getWorldPosition(at);
  if (at.y < 0.2) at.set(0, 1.35, 0);
  camera.position.set(0, at.y + 0.02, 1.55);
  camera.lookAt(0, at.y - 0.03, 0);
  const target = new THREE.Object3D();
  target.position.set(0, at.y + 0.05, 1.5);
  scene.add(target);
  if (vrm.lookAt) vrm.lookAt.target = target;

  const fit = () => {
    const [w, h] = [box.clientWidth || 300, box.clientHeight || 300];
    renderer.setSize(w, h, false);
    camera.aspect = w / h;
    camera.updateProjectionMatrix();
  };
  fit();
  const watch = new ResizeObserver(fit);
  watch.observe(box);

  const face = vrm.expressionManager;
  const began = performance.now();
  let last = began;
  let blink = -2;
  let open = 0;
  let vowel = 0;
  let frame = 0;
  const calm = matchMedia("(prefers-reduced-motion: reduce)").matches ? 0.2 : 1;
  const draw = () => {
    frame = requestAnimationFrame(draw);
    const now = performance.now();
    const dt = Math.min((now - last) / 1000, 0.1);
    const t = (now - began) / 1000;
    last = now;
    const m = mood();
    open += ((m === "speaking" ? level() : 0) - open) * 0.5;
    // Moving between vowels looks far more like speech than one shape opening and closing.
    vowel += dt * 7;
    const mix = (i: number) => Math.max(0, Math.cos(((vowel % 5) - i) * 1.257)) * open;
    ["aa", "ih", "ou", "ee", "oh"].forEach((name, i) => face?.setValue(name, name === "aa" ? Math.max(open * 0.55, mix(i)) : mix(i) * 0.6));
    blink += dt;
    if (blink > 0.16) blink = -(1.8 + Math.random() * 3.5);
    face?.setValue("blink", blink > 0 ? Math.sin((blink / 0.16) * Math.PI) : 0);
    face?.setValue("happy", m === "listening" ? 0.25 : 0.12);
    const breath = Math.sin(t * 1.6) * 0.012;
    chest?.rotation.set(breath, 0, 0);
    spine?.rotation.set(0, Math.sin(t * 0.5) * 0.02 * calm, Math.sin(t * 0.4) * 0.012 * calm);
    neck?.rotation.set(0, Math.sin(t * 0.37) * 0.05 * calm, 0);
    head?.rotation.set(
      (m === "thinking" ? -0.12 : 0) + open * 0.05 * Math.sin(t * 5) * calm,
      Math.sin(t * 0.29) * 0.06 * calm,
      m === "listening" ? 0.08 : Math.sin(t * 0.8) * 0.02 * calm,
    );
    target.position.x = m === "thinking" ? 0.5 : Math.sin(t * 0.2) * 0.08;
    target.position.y = at.y + (m === "thinking" ? 0.4 : 0.05);
    vrm.update(dt);
    renderer.render(scene, camera);
  };
  draw();
  return () => {
    cancelAnimationFrame(frame);
    watch.disconnect();
    VRMUtils.deepDispose(vrm.scene);
    renderer.dispose();
    renderer.domElement.remove();
  };
}
