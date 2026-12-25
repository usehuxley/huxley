//! The Redis commands `redis.command` runs (ADR-143): everyday reads and
//! writes on strings, keys, hashes, lists, sets and sorted sets. Commands
//! that administer the server, run scripts, change the connection's state
//! (`SELECT`, `MULTI`, `CLIENT`, `SUBSCRIBE`) or walk every key (`KEYS`)
//! aren't here, so a pooled connection is always as it was opened.

/// What a command does, for read-only databases.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RedisAccess {
    Read,
    Write,
}

/// How the reply reads best as JSON.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RedisReply {
    /// As the server sends it.
    Plain,
    /// A flat list of field, value pairs (RESP2's `HGETALL`) as an object.
    Pairs,
}

/// A command Huxley runs: its name, access and reply shape.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RedisCommand {
    pub name: &'static str,
    pub access: RedisAccess,
    pub reply: RedisReply,
}

const fn read(name: &'static str) -> RedisCommand {
    RedisCommand {
        name,
        access: RedisAccess::Read,
        reply: RedisReply::Plain,
    }
}

const fn write(name: &'static str) -> RedisCommand {
    RedisCommand {
        name,
        access: RedisAccess::Write,
        reply: RedisReply::Plain,
    }
}

/// Every command `redis.command` runs.
pub const REDIS_COMMANDS: &[RedisCommand] = &[
    // Strings.
    read("GET"),
    read("MGET"),
    read("STRLEN"),
    read("GETRANGE"),
    write("SET"),
    write("MSET"),
    write("SETNX"),
    write("GETDEL"),
    write("GETEX"),
    write("INCR"),
    write("INCRBY"),
    write("INCRBYFLOAT"),
    write("DECR"),
    write("DECRBY"),
    write("APPEND"),
    // Keys.
    read("EXISTS"),
    read("TTL"),
    read("PTTL"),
    read("TYPE"),
    read("SCAN"),
    write("DEL"),
    write("UNLINK"),
    write("EXPIRE"),
    write("PEXPIRE"),
    write("EXPIREAT"),
    write("PERSIST"),
    write("RENAME"),
    // Hashes.
    read("HGET"),
    read("HMGET"),
    RedisCommand {
        name: "HGETALL",
        access: RedisAccess::Read,
        reply: RedisReply::Pairs,
    },
    read("HKEYS"),
    read("HVALS"),
    read("HLEN"),
    read("HEXISTS"),
    read("HSCAN"),
    write("HSET"),
    write("HSETNX"),
    write("HDEL"),
    write("HINCRBY"),
    write("HINCRBYFLOAT"),
    // Lists.
    read("LRANGE"),
    read("LLEN"),
    read("LINDEX"),
    write("LPUSH"),
    write("RPUSH"),
    write("LPOP"),
    write("RPOP"),
    write("LREM"),
    write("LSET"),
    write("LTRIM"),
    // Sets.
    read("SMEMBERS"),
    read("SISMEMBER"),
    read("SMISMEMBER"),
    read("SCARD"),
    read("SSCAN"),
    write("SADD"),
    write("SREM"),
    write("SPOP"),
    // Sorted sets.
    read("ZRANGE"),
    read("ZSCORE"),
    read("ZMSCORE"),
    read("ZRANK"),
    read("ZCARD"),
    read("ZCOUNT"),
    read("ZSCAN"),
    write("ZADD"),
    write("ZREM"),
    write("ZINCRBY"),
    // Streams (adding and reading, not consumer groups).
    read("XRANGE"),
    read("XLEN"),
    write("XADD"),
    // Other.
    read("PING"),
    write("PUBLISH"),
];

/// The command named `name` (any case), if Huxley runs it.
pub fn redis_command(name: &str) -> Option<&'static RedisCommand> {
    REDIS_COMMANDS
        .iter()
        .find(|c| c.name.eq_ignore_ascii_case(name.trim()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn commands_are_found_in_any_case_and_dangerous_ones_never() {
        assert_eq!(redis_command("get").unwrap().access, RedisAccess::Read);
        assert_eq!(redis_command("Set").unwrap().access, RedisAccess::Write);
        assert_eq!(redis_command("HGETALL").unwrap().reply, RedisReply::Pairs);
        for name in [
            "KEYS",
            "FLUSHALL",
            "FLUSHDB",
            "CONFIG",
            "EVAL",
            "EVALSHA",
            "FCALL",
            "SCRIPT",
            "MULTI",
            "EXEC",
            "SELECT",
            "CLIENT",
            "SUBSCRIBE",
            "MONITOR",
            "DEBUG",
            "SHUTDOWN",
            "MIGRATE",
            "MOVE",
            "SWAPDB",
            "ACL",
            "AUTH",
            "HELLO",
            "MODULE",
            "SAVE",
            "BGSAVE",
            "REPLICAOF",
            "SLAVEOF",
            "BLPOP",
            "WAIT",
            "OBJECT",
            "DUMP",
            "RESTORE",
            "SORT",
        ] {
            assert!(redis_command(name).is_none(), "{name}");
        }
        let mut names: Vec<_> = REDIS_COMMANDS.iter().map(|c| c.name).collect();
        names.sort_unstable();
        names.dedup();
        assert_eq!(names.len(), REDIS_COMMANDS.len());
    }
}
