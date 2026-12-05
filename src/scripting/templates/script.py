import wrath

# Each object this script is on gets its own copy of these variables.
speed = 5.0


def start(obj):
    """Runs once, before the first update."""
    wrath.log(f"Hello from {obj.name}")


def update(obj, dt):
    """Runs every frame. dt is the seconds since the last frame."""
    x, y, z = obj.position
    if wrath.key_held("left") or wrath.key_held("a"):
        x -= speed * dt
    if wrath.key_held("right") or wrath.key_held("d"):
        x += speed * dt
    obj.position = (x, y, z)
