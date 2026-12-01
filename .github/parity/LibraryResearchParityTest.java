package toniarts.openkeeper.tools.convert.map;

import com.simsilica.es.Entity;
import com.simsilica.es.EntityId;
import com.simsilica.es.base.DefaultEntityData;
import java.lang.reflect.InvocationHandler;
import java.lang.reflect.Proxy;
import java.nio.file.Files;
import java.nio.file.Path;
import java.util.ArrayList;
import java.util.EnumSet;
import java.util.List;
import java.util.Locale;
import java.util.Map;
import java.util.stream.Collectors;
import org.junit.jupiter.api.Test;
import toniarts.openkeeper.common.RoomInstance;
import toniarts.openkeeper.game.component.ObjectComponent;
import toniarts.openkeeper.game.component.Owner;
import toniarts.openkeeper.game.component.Position;
import toniarts.openkeeper.game.component.Spellbook;
import toniarts.openkeeper.game.component.Stored;
import toniarts.openkeeper.game.controller.ILevelInfo;
import toniarts.openkeeper.game.controller.IPlayerController;
import toniarts.openkeeper.game.controller.ObjectsController;
import toniarts.openkeeper.game.controller.creature.ICreatureController;
import toniarts.openkeeper.game.controller.player.PlayerResearchControl;
import toniarts.openkeeper.game.controller.player.PlayerRoomControl;
import toniarts.openkeeper.game.controller.player.PlayerSpellControl;
import toniarts.openkeeper.game.controller.room.AbstractRoomController.ObjectType;
import toniarts.openkeeper.game.controller.room.LibraryController;
import toniarts.openkeeper.game.controller.room.storage.RoomSpecialControl;
import toniarts.openkeeper.game.controller.room.storage.RoomSpellBookControl;
import toniarts.openkeeper.game.data.Keeper;
import toniarts.openkeeper.game.data.ResearchableEntity;
import toniarts.openkeeper.game.data.ResearchableType;
import toniarts.openkeeper.game.logic.PlayerSpellbookSystem;
import toniarts.openkeeper.game.map.WallSection;
import toniarts.openkeeper.game.map.WallSection.WallDirection;
import toniarts.openkeeper.game.task.creature.Research;
import toniarts.openkeeper.utils.Point;

import static org.junit.jupiter.api.Assertions.assertEquals;
import static org.junit.jupiter.api.Assertions.assertNull;

/** A synthetic room and creature inputs, but the original storage, task and ECS code. */
class LibraryResearchParityTest {
    private static final short OLD_OWNER = 3;
    private static final short NEW_OWNER = 4;
    private static final Point LEFT = new Point(2, 2);
    private static final Point RIGHT = new Point(3, 2);

    private final DefaultEntityData data = new DefaultEntityData();
    private final List<String> trace = new ArrayList<>();
    private LibraryController room;
    private RoomSpellBookControl books;
    private RoomSpecialControl specials;

    @Test
    void matchesLibraryResearchTrace() throws Exception {
        var library = new Room();
        library.setRoomId((short) 6);
        library.setFlags(EnumSet.of(Room.RoomFlag.BUILDABLE, Room.RoomFlag.HAS_WALLS,
                Room.RoomFlag.SPECIAL_TILES, Room.RoomFlag.SPECIAL_WALLS));
        library.setObjects(List.of((short) 64, (short) 0, (short) 0, (short) 58,
                (short) 0, (short) 0, (short) 0, (short) 0));
        var spell = new KeeperSpell();
        spell.setKeeperSpellId((short) 8);
        var step = new Variable.ResearchOrder();
        step.setType(Variable.ResearchOrder.ResearchOrderType.SPELL);
        step.setTypeId(8);
        step.setResearchPoints(3);

        var definitions = Map.of(
                4, definition(4, GameObject.ObjectFlag.OBJECT_TYPE_SPELL_BOOK),
                58, definition(58), 64, definition(64),
                117, definition(117, GameObject.ObjectFlag.OBJECT_TYPE_SPECIAL),
                118, definition(118, GameObject.ObjectFlag.OBJECT_TYPE_SPECIAL),
                119, definition(119, GameObject.ObjectFlag.OBJECT_TYPE_SPECIAL));
        var things = List.of(thing(4, 2, 2, 8), thing(117, 3, 2, 0),
                thing(118, 4, 2, 0), thing(119, 3, 2, 0));
        var kwd = proxy(IKwdFile.class, (p, m, a) -> switch (m.getName()) {
            case "getObject" -> definitions.get(a[0]);
            case "getKeeperSpellById" -> spell;
            case "getThings" -> things;
            case "getResearchOrder" -> List.of(step);
            default -> throw new UnsupportedOperationException(m.getName());
        });
        var old = keeper(OLD_OWNER, kwd, spell, library);
        var next = keeper(NEW_OWNER, kwd, spell, library);
        var neutral = new Keeper(false, (short) 2);
        var level = proxy(ILevelInfo.class, (p, m, a) -> switch (m.getName()) {
            case "getPlayer" -> ((Short) a[0]) == 2 ? neutral : null;
            default -> throw new UnsupportedOperationException(m.getName());
        });
        var objects = new ObjectsController(kwd, data, Map.of(), () -> 0, null, level);
        EntityId loose = findObject(4);
        EntityId a = findObject(117);
        EntityId b = findObject(118);
        EntityId c = findObject(119);
        var looseBook = data.getComponent(loose, Spellbook.class);
        assertEquals(ResearchableType.SPELL, looseBook.type);
        assertEquals((short) 8, looseBook.typeId);
        assertNull(data.getComponent(loose, Stored.class));

        var instance = new RoomInstance(library);
        instance.setOwnerId(OLD_OWNER);
        for (int x = 1; x <= 4; x++) {
            for (int y = 1; y <= 3; y++) {
                instance.addCoordinate(new Point(x, y));
            }
        }
        instance.setWallSections(List.of(new WallSection(WallDirection.SOUTH,
                List.of(new Point(1, 1), new Point(2, 1), new Point(3, 1), new Point(4, 1)))));
        room = new LibraryController(data.createEntity(), data, kwd, instance, objects, () -> 0);
        room.construct();
        old.getRoomControl().init(List.of(room));
        books = (RoomSpellBookControl) room.getObjectControl(ObjectType.SPELL_BOOK);
        specials = (RoomSpecialControl) room.getObjectControl(ObjectType.SPECIAL);
        var task = new Research(null, null, RIGHT, OLD_OWNER, room, null, old.getResearchControl(), objects);
        var system = new PlayerSpellbookSystem(data, kwd, List.of(old, next));

        String shelves = room.getFloorFurniture().stream()
                .map(id -> data.getComponent(id, Position.class).position)
                .map(pos -> (int) pos.x + "," + (int) pos.z).sorted().collect(Collectors.joining(" "));
        trace.add("library " + room.getOwnerId() + " " + shelves + " " + capacity());
        system.processTick(0);
        trace.add("start " + target(old) + " " + target(next) + " owned=" + ownedRule(old, next));
        trace.add("loose " + position(loose));

        assertNull(specials.addItem(a, LEFT));
        trace.add("left " + position(a) + " " + capacity());
        assertNull(specials.addItem(b, new Point(4, 2)));
        trace.add("right " + position(b) + " " + capacity());
        assertNull(specials.addItem(c, LEFT));
        trace.add("preferred " + position(a) + " " + position(c) + " " + capacity());
        work(task, 1);
        trace.add("progress " + target(old));
        work(task, 2);
        assertEquals(1, books.getItems().size());
        EntityId first = books.getItems().iterator().next();
        trace.add("first " + position(b) + " " + position(first) + " next=" + target(old) + " " + capacity());

        system.processTick(0);
        trace.add("discover " + spell(old));
        work(task, 3);
        assertEquals(List.of(first), new ArrayList<>(books.getItems()));
        trace.add("wait " + target(old) + " " + capacity());
        work(task, 2);
        assertEquals(List.of(first), new ArrayList<>(books.getItems()));
        trace.add("retry " + target(old) + " " + capacity());

        assertNull(specials.addItem(a, RIGHT));
        assertEquals(loose, books.addItem(loose, null));
        specials.removeItem(c);
        specials.removeItem(c);
        trace.add("released " + position(c) + " " + position(a) + " " + capacity());
        work(task, 1);
        assertEquals(2, books.getItems().size());
        EntityId second = books.getItems().stream().filter(id -> !id.equals(first)).findFirst().orElseThrow();
        trace.add("second " + position(second) + " " + spell(old) + " next=" + target(old) + " " + capacity());
        system.processTick(0);
        trace.add("upgrade " + spell(old));

        room.captured(NEW_OWNER);
        old.getRoomControl().onCapturedByEnemy(room);
        next.getRoomControl().onCaptured(room);
        trace.add("capture " + position(first) + " " + position(a) + " " + position(c) + " owned=" + ownedRule(old, next));
        trace.add("before-transfer " + spell(old) + " " + spell(next));
        system.processTick(0);
        trace.add("transfer " + spell(old) + " " + spell(next) + " next=" + target(next));

        removeShelf(RIGHT);
        trace.add("shelf-removed " + position(first) + " " + position(b) + " " + spell(next) + " " + capacity());
        system.processTick(0);
        trace.add("downgrade " + spell(next));
        books.removeItem(second);
        trace.add("book-released " + position(second) + " " + position(a) + " " + capacity());
        system.processTick(0);
        trace.add("forget " + spell(next));

        assertNull(books.addItem(loose, RIGHT));
        trace.add("editor-book " + position(loose) + " " + capacity());
        books.removeItem(loose);
        system.processTick(0);
        trace.add("transient " + spell(next) + " " + capacity());
        assertNull(books.addItem(loose, null));
        system.processTick(0);
        trace.add("editor-discover " + spell(next));
        removeShelf(LEFT);
        system.processTick(0);
        trace.add("no-shelves " + spell(next) + " " + capacity());
        assertEquals(Files.readString(Path.of(System.getenv("OPENKEEPER_LIBRARY_TRACE"))).stripTrailing(),
                String.join("\n", trace));
        system.stop();
    }

    private void removeShelf(Point tile) {
        var cabinet = room.getFloorFurniture().stream().filter(id -> {
            var pos = data.getComponent(id, Position.class).position;
            return pos.x == tile.x && pos.z == tile.y;
        }).findFirst().orElseThrow();
        room.getFloorFurniture().remove(cabinet);
        data.removeEntity(cabinet);
        room.getObjectControl(ObjectType.RESEARCHER).updateMaxCapacity();
        books.updateMaxCapacity();
        specials.updateMaxCapacity();
        books.furnitureChanged();
        specials.furnitureChanged();
    }

    private String capacity() {
        assertEquals(books.getMaxCapacity(), specials.getMaxCapacity());
        assertEquals(books.getCurrentCapacity(), specials.getCurrentCapacity());
        return books.getCurrentCapacity() + "/" + books.getMaxCapacity() + " workers=" + room.getMaxCapacity(ObjectType.RESEARCHER);
    }

    private EntityId findObject(int objectId) {
        var entities = data.getEntities(ObjectComponent.class);
        try {
            return entities.stream().filter(entity -> entity.get(ObjectComponent.class).objectId == objectId)
                    .map(Entity::getId).findFirst().orElseThrow();
        } finally {
            entities.release();
        }
    }

    private String position(EntityId id) {
        var pos = data.getComponent(id, Position.class).position;
        short owner = data.getComponent(id, Owner.class).ownerId;
        return String.format(Locale.ROOT, "%d:(%.4f,%.4f,%.4f)", owner, pos.x, pos.y, pos.z);
    }

    private static void work(Research task, int points) {
        task.executeTask(proxy(ICreatureController.class, (p, m, a) -> switch (m.getName()) {
            case "getResearchPerTick" -> points;
            default -> throw new UnsupportedOperationException(m.getName());
        }), 0);
    }

    private static IPlayerController keeper(short id, IKwdFile kwd, KeeperSpell spell, Room room) {
        var keeper = new Keeper(false, id);
        var spells = new PlayerSpellControl(keeper, List.of(spell));
        spells.setTypeAvailable(spell, true, false);
        var rooms = new PlayerRoomControl(keeper, List.of(room));
        rooms.setTypeAvailableWhenOwned(room);
        var research = new PlayerResearchControl(keeper, kwd);
        research.initialize();
        return proxy(IPlayerController.class, (p, m, a) -> switch (m.getName()) {
            case "getKeeper" -> keeper;
            case "getSpellControl" -> spells;
            case "getRoomControl" -> rooms;
            case "getResearchControl" -> research;
            default -> throw new UnsupportedOperationException(m.getName());
        });
    }

    private static String ownedRule(IPlayerController old, IPlayerController next) {
        return ownsRoomType(old) + "," + ownsRoomType(next);
    }

    private static boolean ownsRoomType(IPlayerController player) {
        return player.getKeeper().getAvailableRooms().stream()
                .anyMatch(item -> item.getId() == 6 && item.isDiscovered());
    }

    private static String spell(IPlayerController player) {
        return state(player.getKeeper().getAvailableSpells().getFirst());
    }

    private static String target(IPlayerController player) {
        return state(player.getKeeper().getCurrentResearch());
    }

    private static String state(ResearchableEntity item) {
        return item == null ? "-" : item.getResearchableType().name() + ":" + item.getId()
                + ":" + item.getResearch() + ":" + item.isDiscovered() + ":" + item.isUpgraded();
    }

    private static Thing.Object thing(int id, int x, int y, int spell) {
        var thing = new Thing.Object();
        thing.setObjectId((short) id);
        thing.setPlayerId((short) 2);
        thing.setPosX(x);
        thing.setPosY(y);
        thing.setKeeperSpellId(spell);
        return thing;
    }

    private static GameObject definition(int id, GameObject.ObjectFlag... flags) {
        var definition = new GameObject();
        definition.setObjectId((short) id);
        var set = EnumSet.noneOf(GameObject.ObjectFlag.class);
        set.addAll(List.of(flags));
        definition.setFlags(set);
        return definition;
    }

    private static <T> T proxy(Class<T> type, InvocationHandler handler) {
        return type.cast(Proxy.newProxyInstance(type.getClassLoader(), new Class<?>[]{type}, handler));
    }
}
