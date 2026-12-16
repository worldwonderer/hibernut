#[global_allocator]
static ALLOC: hibernut::util::Allocator = hibernut::util::Allocator;

fn main() {
    hibernut::cli::main()
}
