use std::env;
use std::fs;

fn load_todos(path: &str) -> Vec<String> {
    match fs::read_to_string(path) {
        Ok(text) => text.lines().map(|l| l.to_string()).collect(),
        Err(_) => Vec::new(),
    }
}

fn main() {
    let args: Vec<String> = env::args().collect();
    let mut todos = load_todos("todos.txt");

    match args[1].as_str() {
        "add" => {
            let task = args[2];
            todos.push(task);
            println!("Added!");
        }
        "list" => {
            for (i, t) in todos.iter().enumerate() {
                println!("{}. {}", i + 1, t);
            }
        }
        _ => println!("unknown command"),
    }
}
