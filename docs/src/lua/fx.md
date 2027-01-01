<!-- Made by the test of crates/gs-script/src/reference.rs; do not edit. -->

# Visible effects

Beams, explosions, lights, smoke and the player's screen. They cost the server almost nothing and need no object. A place is `{x, y, z}` or an object. Every function of `hl.fx` takes these options besides its own: `to`, the one player who sees it (without it, everybody who could see the place; 0 for everybody), `color` as `{r, g, b}`, and `life` in seconds, at most 25.5. Examples: [A laser](../mods/recipes.md#a-stronger-gun-with-a-laser) and [Kills in a row](../mods/recipes.md#kills-in-a-row).

## fx

```lua
hl.fx
```

Effects the players see. They cost the server almost nothing.

## screen

```lua
hl.screen
```

Effects on the screen of one player, or of everybody for 0.

## hl.fx.beam

```lua
hl.fx.beam(from: integer|number[], to: integer|number[], options: table?)
```

A beam between two places. At an entity it follows the entity. Options: color, sprite, life, width (2), noise (0 to 255, a shaking line), speed (moves the sprite along), brightness.

## hl.fx.ring

```lua
hl.fx.ring(at: integer|number[], radius: number, options: table?)
```

A ring that grows to this radius. Options: shape ('cylinder', 'disk' or 'torus'), color, sprite, life, width (16, its height), noise, speed, brightness.

## hl.fx.trail

```lua
hl.fx.trail(ent: integer, options: table?)
```

A tail behind a moving entity. Options: color, sprite, life (how long the tail is, in seconds), width (4), brightness.

## hl.fx.stop_beams

```lua
hl.fx.stop_beams(ent: integer, options: table?)
```

Ends the beams and the trail of an entity.

## hl.fx.explosion

```lua
hl.fx.explosion(at: integer|number[], options: table?)
```

An explosion, without damage. Options: sprite, scale (2.5), fps (15), and light, sound and particles, which false turns off.

## hl.fx.sprite

```lua
hl.fx.sprite(at: integer|number[], options: table?)
```

Plays a sprite once. Options: sprite, scale, brightness.

## hl.fx.glow

```lua
hl.fx.glow(at: integer|number[], options: table?)
```

A sprite that fades away. Options: sprite, life, scale, brightness.

## hl.fx.smoke

```lua
hl.fx.smoke(at: integer|number[], options: table?)
```

A puff of smoke that rises. Options: sprite, scale (2), fps (10).

## hl.fx.fire

```lua
hl.fx.fire(at: integer|number[], options: table?)
```

Flames over an area. Options: sprite, radius (60), count (10), life (2).

## hl.fx.light

```lua
hl.fx.light(at: integer|number[], options: table?)
```

Lights up the place. Options: color, radius (200), life, decay (units the radius loses each second).

## hl.fx.sparks

```lua
hl.fx.sparks(at: integer|number[], options: table?)
```

Sparks.

## hl.fx.gunshot

```lua
hl.fx.gunshot(at: integer|number[], options: table?)
```

Dust and the sound of a bullet that hits a wall.

## hl.fx.ricochet

```lua
hl.fx.ricochet(at: integer|number[], options: table?)
```

The flash and the sound of a bullet that bounces off. Options: scale.

## hl.fx.teleport

```lua
hl.fx.teleport(at: integer|number[], options: table?)
```

The splash of a teleport.

## hl.fx.blood

```lua
hl.fx.blood(at: integer|number[], options: table?)
```

Blood. Options: scale (10), palette (247, red).

## hl.fx.tracer

```lua
hl.fx.tracer(from: integer|number[], to: integer|number[], options: table?)
```

The streak of a bullet.

## hl.fx.burst

```lua
hl.fx.burst(at: integer|number[], options: table?)
```

Particles that fly apart. Options: radius (50), life, palette (250).

## hl.fx.implosion

```lua
hl.fx.implosion(at: integer|number[], options: table?)
```

Streaks that fly to the place. Options: radius (100), count (40), life (0.5).

## hl.fx.fountain

```lua
hl.fx.fountain(from: integer|number[], to: integer|number[], options: table?)
```

Sprites thrown from one place towards another. Options: sprite, count (10), life, scale (0.5), speed (100), spread (50).

## hl.fx.line

```lua
hl.fx.line(from: integer|number[], to: integer|number[], options: table?)
```

A dotted line. Good for showing an area while you build. Options: color, life.

## hl.fx.box

```lua
hl.fx.box(mins: integer|number[], maxs: integer|number[], options: table?)
```

A dotted box between two corners. Options: color, life.

## hl.fx.break_model

```lua
hl.fx.break_model(at: integer|number[], model: string, options: table?)
```

Pieces of a model that fall. Options: count (10), life (2.5), material ('glass', 'metal', 'flesh', 'wood' or 'concrete', for the sound), size, velocity, spread (100).

## hl.fx.throw_model

```lua
hl.fx.throw_model(at: integer|number[], model: string, options: table?)
```

One model that flies and falls. Options: velocity, yaw, life (2.5).

## hl.fx.icon

```lua
hl.fx.icon(player: integer, sprite: string, options: table?)
```

A sprite above a player's head. Options: life (2), height (35).

## hl.fx.stop_icons

```lua
hl.fx.stop_icons(player: integer, options: table?)
```

Takes away the sprites above a player's head.

## hl.fx.raw

```lua
hl.fx.raw(bytes: string, options: table?)
```

Any other effect, as the bytes of its message. See [`hl.file.pack`](files.md#hlfilepack). Options: at, a place: only those who could see it get it.

## hl.screen.fade

```lua
hl.screen.fade(player: integer, options: table?)
```

Colors the screen and clears it again. Options: color (black), alpha (255), seconds (1, how long the change takes), hold (0), out = true to go from clear to the color, stay = true to keep it until the next fade.

## hl.screen.shake

```lua
hl.screen.shake(player: integer, options: table?)
```

Shakes the screen. Options: strength (4, at most 7.9), seconds (1, at most 7.9), speed (40).

## hl.screen.progress

```lua
hl.screen.progress(player: integer, seconds: integer?)
```

The bar that fills, as while defusing. 0 or nothing takes it away.

## hl.screen.icon

```lua
hl.screen.icon(player: integer, name: string, options: table|false?)
```

An icon at the left of the screen, such as 'dmg_heat', 'dmg_cold', 'buyzone' or 'c4'. Options: color, flash = true. false takes it away.
