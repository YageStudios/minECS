import { Component, Schema, defaultValue, type } from "../../src/index";

// Register in operation order so the example shares the same registry as the other operations.
export function registerMovementComponent(name: string) {
  if (name === "Position") {
    @Component()
    class Position extends Schema {
      @type("number")
      @defaultValue(0)
      x: number;

      @type("number")
      @defaultValue(0)
      y: number;
    }
    return Position;
  }
  if (name === "Velocity") {
    @Component()
    class Velocity extends Schema {
      @type("number")
      @defaultValue(0)
      x: number;

      @type("number")
      @defaultValue(0)
      y: number;
    }
    return Velocity;
  }
  throw new Error(`unknown generated component ${name}`);
}
